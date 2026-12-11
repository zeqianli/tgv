use crate::tracks::{TRACK_PREFERENCES, UcscApiTrackService, UcscDbTrackService};
use crate::{error::Error, reference::Reference, tracks::UcscHost};
use async_compression::tokio::bufread::GzipDecoder;
use bigtools::BigBedRead;
use futures::TryStreamExt;
use reqwest::{Client, Response, StatusCode};
use sqlx::{
    AssertSqlSafe, MySqlPool, Pool, Row,
    mysql::MySqlPoolOptions,
    sqlite::{Sqlite, SqliteConnectOptions, SqlitePool, SqlitePoolOptions},
};
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::time::{Duration, Instant};
use tokio::io::{AsyncBufReadExt, AsyncWriteExt, BufReader};
use tokio_util::io::StreamReader;

const UCSC_MARIADB_CONNECT_TIMEOUT: Duration = Duration::from_secs(5);
const UCSC_HTTPS_CONNECT_TIMEOUT: Duration = Duration::from_secs(10);
const UCSC_HTTPS_REQUEST_TIMEOUT: Duration = Duration::from_secs(30 * 60);

/// Download data from UCSC mariaDB to a local sqlite file.
pub struct UCSCDownloader {
    reference: Reference,

    /// TGV main cache directory. Reference data are stored in cache_dir/reference_name/.
    cache_dir: String,

    source: UCSCDownloadSource,
}

/// The source to use when downloading UCSC assembly data.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub enum UCSCDownloadSource {
    /// Try MariaDB first, then fall back to HTTPS when it fails.
    #[default]
    Automatic,

    /// Only download from UCSC MariaDB.
    MariaDbOnly,

    /// Only download from UCSC HTTPS table dumps.
    HttpsOnly,
}

/// UCSC column type. Used to map MySQL types to SQLite types.
#[derive(Clone, Copy, Debug)]
enum UCSCColumnType {
    UnsignedInt,
    Int,
    Float,
    Blob,
    String,
}

#[derive(Debug, PartialEq)]
enum UCSCFieldValue {
    Integer(Option<i64>),
    Float(Option<f64>),
    Blob(Option<Vec<u8>>),
    String(Option<String>),
}

impl UCSCColumnType {
    fn to_sqlite_type(&self) -> &str {
        match self {
            UCSCColumnType::UnsignedInt => "INTEGER",
            UCSCColumnType::Int => "INTEGER",
            UCSCColumnType::Float => "REAL",
            UCSCColumnType::Blob => "BLOB",
            UCSCColumnType::String => "TEXT",
        }
    }
}

fn validate_https_column_count(
    field_count: usize,
    expected_column_count: usize,
    table_name: &str,
    row_number: usize,
) -> Result<(), Error> {
    if field_count != expected_column_count {
        return Err(Error::ParsingError(format!(
            "The UCSC {table_name} dump has {field_count} columns on row {row_number}; expected {expected_column_count}."
        )));
    }
    Ok(())
}

fn parse_https_field(
    field: &[u8],
    column_type: UCSCColumnType,
    table_name: &str,
    column_name: &str,
    row_number: usize,
) -> Result<UCSCFieldValue, Error> {
    let is_null = field == b"\\N";
    match column_type {
        UCSCColumnType::UnsignedInt | UCSCColumnType::Int => Ok(UCSCFieldValue::Integer(
            (!is_null)
                .then(|| {
                    std::str::from_utf8(field)
                        .map_err(|error| {
                            Error::ParsingError(format!(
                                "The UCSC {table_name}.{column_name} value on row {row_number} is not UTF-8: {error}."
                            ))
                        })?
                        .parse::<i64>()
                        .map_err(|error| {
                            Error::ParsingError(format!(
                                "The UCSC {table_name}.{column_name} value on row {row_number} is not an integer: {error}."
                            ))
                        })
                })
                .transpose()?,
        )),
        UCSCColumnType::Float => Ok(UCSCFieldValue::Float(
            (!is_null)
                .then(|| {
                    std::str::from_utf8(field)
                        .map_err(|error| {
                            Error::ParsingError(format!(
                                "The UCSC {table_name}.{column_name} value on row {row_number} is not UTF-8: {error}."
                            ))
                        })?
                        .parse::<f64>()
                        .map_err(|error| {
                            Error::ParsingError(format!(
                                "The UCSC {table_name}.{column_name} value on row {row_number} is not a number: {error}."
                            ))
                        })
                })
                .transpose()?,
        )),
        UCSCColumnType::Blob => Ok(UCSCFieldValue::Blob((!is_null).then(|| field.to_vec()))),
        UCSCColumnType::String => Ok(UCSCFieldValue::String(
            (!is_null)
                .then(|| {
                    std::str::from_utf8(field)
                        .map_err(|error| {
                            Error::ParsingError(format!(
                                "The UCSC {table_name}.{column_name} value on row {row_number} is not UTF-8: {error}."
                            ))
                        })
                        .map(str::to_owned)
                })
                .transpose()?,
        )),
    }
}

impl UCSCDownloader {
    pub fn new(
        reference: Reference,
        cache_dir: &str,
        source: UCSCDownloadSource,
    ) -> Result<Self, Error> {
        let cache_dir = reference.cache_dir(cache_dir);
        std::fs::create_dir_all(Path::new(&cache_dir))
            .map_err(|e| Error::IOError(format!("Failed to create genome directory: {}", e)))?;
        Ok(Self {
            reference: reference.clone(),
            cache_dir,
            source,
        })
    }

    /// Download data for references. This is the main entry point for downloading data.
    pub async fn download(&self) -> Result<(), Error> {
        // Create SQLite database file path: cache_dir/reference_name/tracks.sqlite

        let db_path = Path::new(&self.cache_dir).join("tracks.sqlite");

        let db_path_display = db_path.display().to_string();
        log::info!(
            "Database connect: database=local-sqlite connection={} context=download cache reference={}",
            db_path_display,
            self.reference
        );
        let started = Instant::now();
        let sqlite_pool = SqlitePoolOptions::new()
            .max_connections(1)
            .connect_with(
                SqliteConnectOptions::new()
                    .filename(&db_path)
                    .create_if_missing(true),
            )
            .await?;
        log::info!(
            "Database connect result: database=local-sqlite context=download cache reference={} elapsed_ms={}",
            self.reference,
            started.elapsed().as_millis()
        );

        match &self.reference {
            Reference::Hg19 | Reference::Hg38 | Reference::UcscGenome(_) => {
                self.download_for_ucsc_assembly(&self.reference, &sqlite_pool)
                    .await?
            }
            Reference::UcscAccession(_) => {
                self.download_for_ucsc_accession(&self.reference, &sqlite_pool)
                    .await?
            }
            _ => {
                return Err(Error::StateError(
                    "UcscApi cannot be used for a custom reference genome file.".to_string(),
                ));
            }
        }

        sqlite_pool.close().await;
        Ok(())
    }

    /// Download data for UCSC assemblies.
    /// 1. Transfer relevant tables from MariaDB to SQLite.
    /// 2. Find 2bit files from the chromInfo table. Download 2bit files.
    async fn download_for_ucsc_assembly(
        &self,
        reference: &Reference,
        sqlite_pool: &Pool<Sqlite>,
    ) -> Result<(), Error> {
        if self.source == UCSCDownloadSource::MariaDbOnly {
            self.download_from_mysql(reference, sqlite_pool, &UcscHost::Us)
                .await?;
            println!("Successfully downloaded track data for {reference}");
            return Ok(());
        }

        if self.source == UCSCDownloadSource::HttpsOnly {
            self.download_from_https(sqlite_pool).await?;
            println!("Successfully downloaded track data for {reference}");
            return Ok(());
        }

        let mysql = match self
            .download_from_mysql(reference, sqlite_pool, &UcscHost::Us)
            .await
        {
            Ok(()) => {
                println!("Successfully downloaded track data for {reference}");
                return Ok(());
            }
            Err(error) => error,
        };
        eprintln!("UCSC MariaDB is unavailable. Falling back to HTTPS downloads.");

        if let Err(https) = self.download_from_https(sqlite_pool).await {
            return Err(Error::UcscDownloadFallbackError {
                mysql: Box::new(mysql),
                https: Box::new(https),
            });
        }
        println!("Successfully downloaded track data for {reference}");
        Ok(())
    }

    async fn download_from_mysql(
        &self,
        reference: &Reference,
        sqlite_pool: &SqlitePool,
        host: &UcscHost,
    ) -> Result<(), Error> {
        let mysql_url = UcscDbTrackService::get_mysql_url(&self.reference, host)?;
        log::info!(
            "Database connect: database=ucsc-mysql connection={} context=download reference={} host={}",
            mysql_url,
            reference,
            host.to_string()
        );
        let started = Instant::now();
        let mysql_pool = MySqlPoolOptions::new()
            .max_connections(5)
            .acquire_timeout(UCSC_MARIADB_CONNECT_TIMEOUT)
            .connect(&mysql_url)
            .await?;
        log::info!(
            "Database connect result: database=ucsc-mysql context=download reference={} host={} elapsed_ms={}",
            reference,
            host.to_string(),
            started.elapsed().as_millis()
        );

        let mut transaction = sqlite_pool.begin().await?;
        self.transfer_table(&mysql_pool, &mut transaction, "chromInfo")
            .await?;
        self.transfer_table(&mysql_pool, &mut transaction, "chromAlias")
            .await?;
        self.transfer_table(&mysql_pool, &mut transaction, "cytoBandIdeo")
            .await?;
        self.transfer_gene_tracks(&mysql_pool, &mut transaction)
            .await?;
        self.download_genomes(&mut transaction).await?;
        transaction.commit().await?;
        mysql_pool.close().await;
        Ok(())
    }

    /// Import UCSC's compressed table dumps when direct MariaDB access is unavailable.
    async fn download_from_https(&self, sqlite_pool: &SqlitePool) -> Result<(), Error> {
        let client = Client::builder()
            .connect_timeout(UCSC_HTTPS_CONNECT_TIMEOUT)
            .timeout(UCSC_HTTPS_REQUEST_TIMEOUT)
            .build()?;
        let database_url = format!(
            "https://hgdownload.soe.ucsc.edu/goldenPath/{}/database",
            self.reference
        );
        let mut transaction = sqlite_pool.begin().await?;

        for (table_name, columns) in [
            (
                "chromInfo",
                &[
                    ("chrom", UCSCColumnType::String),
                    ("size", UCSCColumnType::UnsignedInt),
                    ("fileName", UCSCColumnType::String),
                ] as &[(&str, UCSCColumnType)],
            ),
            (
                "chromAlias",
                &[
                    ("alias", UCSCColumnType::String),
                    ("chrom", UCSCColumnType::String),
                    ("source", UCSCColumnType::String),
                ] as &[(&str, UCSCColumnType)],
            ),
            (
                "cytoBandIdeo",
                &[
                    ("chrom", UCSCColumnType::String),
                    ("chromStart", UCSCColumnType::UnsignedInt),
                    ("chromEnd", UCSCColumnType::UnsignedInt),
                    ("name", UCSCColumnType::String),
                    ("gieStain", UCSCColumnType::String),
                ] as &[(&str, UCSCColumnType)],
            ),
        ] {
            let url = format!("{database_url}/{table_name}.txt.gz");
            let response =
                client
                    .get(&url)
                    .send()
                    .await
                    .map_err(|source| Error::UcscHttpRequestError {
                        operation: "check for a UCSC table dump",
                        url: url.clone(),
                        source,
                    })?;
            if response.status() == StatusCode::NOT_FOUND
                && matches!(table_name, "chromAlias" | "cytoBandIdeo")
            {
                Self::create_https_table(table_name, columns, &mut transaction).await?;
                log::info!(
                    "UCSC HTTPS table dump is unavailable; created an empty table: reference={} table={}",
                    self.reference,
                    table_name
                );
                continue;
            }
            let response =
                response
                    .error_for_status()
                    .map_err(|source| Error::UcscHttpRequestError {
                        operation: "download a UCSC table dump",
                        url: url.clone(),
                        source,
                    })?;
            self.import_https_table(table_name, columns, &url, response, &mut transaction)
                .await?;
        }

        let mut imported_gene_track = None;
        for table_name in TRACK_PREFERENCES {
            let url = format!("{database_url}/{table_name}.txt.gz");
            let response =
                client
                    .get(&url)
                    .send()
                    .await
                    .map_err(|source| Error::UcscHttpRequestError {
                        operation: "check for a UCSC gene table dump",
                        url: url.clone(),
                        source,
                    })?;
            if response.status() == StatusCode::NOT_FOUND {
                continue;
            }
            let response =
                response
                    .error_for_status()
                    .map_err(|source| Error::UcscHttpRequestError {
                        operation: "download a UCSC gene table dump",
                        url: url.clone(),
                        source,
                    })?;
            self.import_https_table(
                table_name,
                &[
                    ("bin", UCSCColumnType::UnsignedInt),
                    ("name", UCSCColumnType::String),
                    ("chrom", UCSCColumnType::String),
                    ("strand", UCSCColumnType::String),
                    ("txStart", UCSCColumnType::UnsignedInt),
                    ("txEnd", UCSCColumnType::UnsignedInt),
                    ("cdsStart", UCSCColumnType::UnsignedInt),
                    ("cdsEnd", UCSCColumnType::UnsignedInt),
                    ("exonCount", UCSCColumnType::UnsignedInt),
                    ("exonStarts", UCSCColumnType::Blob),
                    ("exonEnds", UCSCColumnType::Blob),
                    ("score", UCSCColumnType::Int),
                    ("name2", UCSCColumnType::String),
                    ("cdsStartStat", UCSCColumnType::String),
                    ("cdsEndStat", UCSCColumnType::String),
                    ("exonFrames", UCSCColumnType::Blob),
                ],
                &url,
                response,
                &mut transaction,
            )
            .await?;
            imported_gene_track = Some(table_name);
            break;
        }

        let imported_gene_track = imported_gene_track.ok_or_else(|| {
            Error::IOError(format!(
                "No supported gene table dump is available for {}.",
                self.reference
            ))
        })?;
        log::info!(
            "Imported UCSC HTTPS table dumps: reference={} gene_track={}",
            self.reference,
            imported_gene_track
        );

        self.download_genomes(&mut transaction).await?;
        transaction.commit().await?;
        Ok(())
    }

    async fn import_https_table(
        &self,
        table_name: &str,
        columns: &[(&str, UCSCColumnType)],
        url: &str,
        response: Response,
        transaction: &mut sqlx::Transaction<'_, Sqlite>,
    ) -> Result<(), Error> {
        println!("Importing {table_name} over HTTPS...");

        Self::create_https_table(table_name, columns, transaction).await?;

        let column_names = columns
            .iter()
            .map(|(name, _)| *name)
            .collect::<Vec<_>>()
            .join(", ");
        let placeholders = vec!["?"; columns.len()].join(", ");
        let insert_sql =
            format!("INSERT INTO {table_name} ({column_names}) VALUES ({placeholders})");

        let stream = response.bytes_stream().map_err(std::io::Error::other);
        let reader = StreamReader::new(stream);
        let decoder = GzipDecoder::new(BufReader::new(reader));
        let mut reader = BufReader::new(decoder);
        let mut line = Vec::new();
        let mut row_number = 0usize;

        loop {
            line.clear();
            if reader
                .read_until(b'\n', &mut line)
                .await
                .map_err(|source| Error::UcscTableReadError {
                    table: table_name.to_owned(),
                    url: url.to_owned(),
                    source,
                })?
                == 0
            {
                break;
            }
            row_number += 1;
            if line.last() == Some(&b'\n') {
                line.pop();
            }
            if line.last() == Some(&b'\r') {
                line.pop();
            }

            let fields = line.split(|byte| *byte == b'\t').collect::<Vec<_>>();
            validate_https_column_count(fields.len(), columns.len(), table_name, row_number)?;

            let mut query = sqlx::query(AssertSqlSafe(insert_sql.as_str()));
            for ((column_name, column_type), field) in columns.iter().zip(fields) {
                query = match parse_https_field(
                    field,
                    *column_type,
                    table_name,
                    column_name,
                    row_number,
                )? {
                    UCSCFieldValue::Integer(value) => query.bind(value),
                    UCSCFieldValue::Float(value) => query.bind(value),
                    UCSCFieldValue::Blob(value) => query.bind(value),
                    UCSCFieldValue::String(value) => query.bind(value),
                };
            }
            query.execute(&mut **transaction).await?;
        }

        if row_number == 0 {
            return Err(Error::IOError(format!(
                "The UCSC {table_name} HTTPS dump is empty."
            )));
        }
        println!("Imported {table_name} ({row_number} rows)");
        Ok(())
    }

    async fn create_https_table(
        table_name: &str,
        columns: &[(&str, UCSCColumnType)],
        transaction: &mut sqlx::Transaction<'_, Sqlite>,
    ) -> Result<(), Error> {
        let column_definitions = columns
            .iter()
            .map(|(name, column_type)| format!("{name} {}", column_type.to_sqlite_type()))
            .collect::<Vec<_>>()
            .join(", ");
        sqlx::query(AssertSqlSafe(format!("DROP TABLE IF EXISTS {table_name}")))
            .execute(&mut **transaction)
            .await?;
        sqlx::query(AssertSqlSafe(format!(
            "CREATE TABLE {table_name} ({column_definitions})"
        )))
        .execute(&mut **transaction)
        .await?;
        Ok(())
    }

    /// Download data for UCSC accessions
    /// 1. Use UCSC API get hub url
    /// 2. Parse hub file for 2bit file paths and bigbed file paths
    /// 3. Download 2bit files
    /// 4. Download Bigbed files. Convert to SQLite tables. (TODO: calculate exonStarts and exonEnds from blockStarts and blockSizes)
    async fn download_for_ucsc_accession(
        &self,
        reference: &Reference,
        sqlite_pool: &Pool<Sqlite>,
    ) -> Result<(), Error> {
        // 1. Get hub url
        let mut ucsc_api_service = UcscApiTrackService::new()?;
        let hub_url = ucsc_api_service
            .get_hub_url_for_genark_accession(&reference.to_string())
            .await?;
        self.download_to_directory(&hub_url).await?;

        // 2. Parse hub file and download files
        println!("Parsing hub file...");
        let hub_content = UcscHubFileParser::parse_hub_file(&hub_url).await?;

        if let Some(twobit_path) = &hub_content.twobit_path {
            self.download_to_directory(twobit_path).await?;
        }

        if let Some(chrom_info_path) = &hub_content.chrom_info_path {
            let local_chrom_info_path = self.download_to_directory(chrom_info_path).await?;
            self.add_chrom_info_to_sqlite(
                &local_chrom_info_path,
                hub_content.twobit_path.as_ref(),
                sqlite_pool,
            )
            .await?;
        }

        if let Some(chrom_alias_path) = &hub_content.chrom_alias_path {
            let local_chrom_alias_path = self.download_to_directory(chrom_alias_path).await?;
            BigBedConverter::save_to_sqlite(
                local_chrom_alias_path.to_str().unwrap(),
                "chromAlias",
                sqlite_pool,
            )
            .await?;
        }

        for (track_name, big_data_url) in hub_content.track_paths.iter() {
            if !(TRACK_PREFERENCES.contains(&track_name.as_str()) || track_name == "cytoBandIdeo") {
                continue;
            }

            let local_big_data_path = self.download_to_directory(big_data_url).await?;
            BigBedConverter::save_to_sqlite(
                local_big_data_path.to_str().unwrap(),
                track_name,
                sqlite_pool,
            )
            .await?;
        }

        Ok(())
    }

    /// Add the chromSizes txt file from UCSC to a sqlite table. Used for UCSC accession download.
    async fn add_chrom_info_to_sqlite(
        &self,
        chrom_info_path: &PathBuf,
        twobit_file_name: Option<&String>,
        sqlite_pool: &SqlitePool,
    ) -> Result<(), Error> {
        let chrom_info_content: String = std::fs::read_to_string(chrom_info_path)?;
        let chrom_info_lines = chrom_info_content.lines().collect::<Vec<_>>();

        println!("twobit_file_name: {:?}", twobit_file_name);

        let drop_sql = "DROP TABLE IF EXISTS chromInfo";
        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=download chromInfo reset",
            drop_sql
        );
        let started = Instant::now();
        sqlx::query(drop_sql).execute(sqlite_pool).await?;
        log::info!(
            "Database query result: database=local-sqlite context=download chromInfo reset elapsed_ms={}",
            started.elapsed().as_millis()
        );

        let create_sql = "CREATE TABLE chromInfo (chrom TEXT, size INTEGER, fileName TEXT)";
        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=download chromInfo create",
            create_sql
        );
        let started = Instant::now();
        sqlx::query(create_sql).execute(sqlite_pool).await?;
        log::info!(
            "Database query result: database=local-sqlite context=download chromInfo create elapsed_ms={}",
            started.elapsed().as_millis()
        );

        let insert_sql = "INSERT INTO chromInfo (chrom, size, fileName) VALUES (?, ?, ?)";
        log::info!(
            "Database batch: database=local-sqlite rows={} sql=\"{}\" context=download chromInfo rows",
            chrom_info_lines.len(),
            insert_sql
        );
        let started = Instant::now();
        for line in chrom_info_lines {
            let fields = line.split("\t").collect::<Vec<&str>>();
            let chrom = fields[0];
            let size = fields[1]
                .parse::<i64>()
                .map_err(|e| Error::IOError(format!("Failed to parse chrom size: {}", e)))?;

            sqlx::query(insert_sql)
                .bind(chrom)
                .bind(size)
                .bind(match twobit_file_name {
                    Some(name) => name.split("/").last().unwrap(),
                    None => "",
                })
                .execute(sqlite_pool)
                .await?;
        }
        log::info!(
            "Database batch result: database=local-sqlite context=download chromInfo rows elapsed_ms={}",
            started.elapsed().as_millis()
        );

        Ok(())
    }

    /// Transfer a MariaDb table to a SQLite table.
    async fn transfer_table(
        &self,
        mysql_pool: &MySqlPool,
        sqlite_transaction: &mut sqlx::Transaction<'_, Sqlite>,
        table_name: &str,
    ) -> Result<&Self, Error> {
        let mut column_types: HashMap<String, UCSCColumnType> = HashMap::new();

        // Check if table exists and get its structure
        let columns_sql = format!("SHOW COLUMNS FROM {}", table_name);
        log::info!(
            "Database query: database=ucsc-mysql sql=\"{}\" context=inspect table schema table={}",
            columns_sql,
            table_name
        );
        let started = Instant::now();
        let columns_info = sqlx::query(AssertSqlSafe(columns_sql))
            .fetch_all(mysql_pool)
            .await?;
        log::info!(
            "Database query result: database=ucsc-mysql context=inspect table schema table={} rows={} elapsed_ms={}",
            table_name,
            columns_info.len(),
            started.elapsed().as_millis()
        );
        if columns_info.is_empty() {
            return Err(Error::IOError(format!(
                "{} table has no columns.",
                table_name
            )));
        }

        // Map MySQL types to SQLite types
        let mut column_defs: Vec<String> = Vec::new();
        let mut valid_columns = Vec::new();

        for col_info in &columns_info {
            let field_name: String = col_info.try_get("Field")?;
            let mysql_type: String = col_info.try_get("Type")?;

            match mysql_type.to_lowercase() {
                t if t.contains("int")
                    || t.contains("tinyint")
                    || t.contains("smallint")
                    || t.contains("mediumint")
                    || t.contains("bigint") =>
                {
                    if t.contains("unsigned") {
                        column_types.insert(field_name.clone(), UCSCColumnType::UnsignedInt);
                    } else {
                        column_types.insert(field_name.clone(), UCSCColumnType::Int);
                    }
                }
                t if t.contains("float")
                    || t.contains("double")
                    || t.contains("decimal")
                    || t.contains("numeric") =>
                {
                    column_types.insert(field_name.clone(), UCSCColumnType::Float);
                }
                t if t.contains("blob") || t.contains("binary") => {
                    column_types.insert(field_name.clone(), UCSCColumnType::Blob);
                }
                t if t.contains("char")
                    || t.contains("text")
                    || t.contains("varchar")
                    || t.contains("enum")
                    || t.contains("set") =>
                {
                    column_types.insert(field_name.clone(), UCSCColumnType::String);
                }
                _ => {
                    return Err(Error::IOError(format!(
                        "Skipping unsupported column type: {} {}",
                        field_name, mysql_type
                    )));
                }
            };

            column_defs.push(format!(
                "{} {}",
                field_name.clone(),
                column_types[&field_name].to_sqlite_type()
            ));
            valid_columns.push(field_name);
        }

        if valid_columns.is_empty() {
            return Err(Error::IOError(format!(
                "{} table has no supported columns.",
                table_name
            )));
        }

        // Drop existing table if it exists, then create fresh
        let drop_sql = format!("DROP TABLE IF EXISTS {}", table_name);
        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=reset transferred table table={}",
            drop_sql,
            table_name
        );
        let started = Instant::now();
        sqlx::query(AssertSqlSafe(drop_sql))
            .execute(&mut **sqlite_transaction)
            .await?;
        log::info!(
            "Database query result: database=local-sqlite context=reset transferred table table={} elapsed_ms={}",
            table_name,
            started.elapsed().as_millis()
        );

        let create_sql = format!("CREATE TABLE {} ({})", table_name, column_defs.join(", "));
        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=create transferred table table={}",
            create_sql,
            table_name
        );
        let started = Instant::now();
        sqlx::query(AssertSqlSafe(create_sql))
            .execute(&mut **sqlite_transaction)
            .await?;
        log::info!(
            "Database query result: database=local-sqlite context=create transferred table table={} elapsed_ms={}",
            table_name,
            started.elapsed().as_millis()
        );

        // Transfer data
        let select_columns = valid_columns.join(", ");
        let query_sql = format!("SELECT {} FROM {}", select_columns, table_name);
        log::info!(
            "Database query: database=ucsc-mysql sql=\"{}\" context=transfer table data table={}",
            query_sql,
            table_name
        );
        let started = Instant::now();
        let rows = sqlx::query(AssertSqlSafe(query_sql))
            .fetch_all(mysql_pool)
            .await?;
        log::info!(
            "Database query result: database=ucsc-mysql context=transfer table data table={} rows={} elapsed_ms={}",
            table_name,
            rows.len(),
            started.elapsed().as_millis()
        );

        if rows.is_empty() {
            println!("{} table is empty, skipping data transfer", table_name);
            return Ok(self);
        }

        // Insert data
        let placeholders = vec!["?"; valid_columns.len()].join(", ");
        let insert_sql = format!(
            "INSERT INTO {} ({}) VALUES ({})",
            table_name, select_columns, placeholders
        );
        log::info!(
            "Database batch: database=local-sqlite rows={} sql=\"{}\" context=insert transferred table rows table={}",
            rows.len(),
            insert_sql,
            table_name
        );

        let started = Instant::now();
        for row in &rows {
            let mut query = sqlx::query(AssertSqlSafe(insert_sql.as_str()));
            for col_name in &valid_columns {
                // Bind values based on SQLite type
                match column_types[col_name] {
                    UCSCColumnType::UnsignedInt => {
                        let value: u64 = row.try_get(col_name.as_str())?;
                        query = query.bind(value as i64);
                    }
                    UCSCColumnType::Int => {
                        let value: i64 = row.try_get(col_name.as_str())?;
                        query = query.bind(value);
                    }
                    UCSCColumnType::Float => {
                        let value: f64 = row.try_get(col_name.as_str())?;
                        query = query.bind(value);
                    }
                    UCSCColumnType::Blob => {
                        let value: Vec<u8> = row.try_get(col_name.as_str())?;
                        query = query.bind(value);
                    }
                    UCSCColumnType::String => {
                        let value: String = row.try_get(col_name.as_str())?;
                        query = query.bind(value);
                    }
                }
            }
            query.execute(&mut **sqlite_transaction).await?;
        }
        log::info!(
            "Database batch result: database=local-sqlite context=insert transferred table rows table={} rows={} elapsed_ms={}",
            table_name,
            rows.len(),
            started.elapsed().as_millis()
        );

        println!(
            "Transferred {} table ({} columns, {} rows)",
            table_name,
            valid_columns.len(),
            rows.len()
        );
        Ok(self)
    }

    /// Find relevant table names and tranfer them from MariaDB to SQLite. Used for UCSC assembly download.
    async fn transfer_gene_tracks(
        &self,
        mysql_pool: &MySqlPool,
        sqlite_transaction: &mut sqlx::Transaction<'_, Sqlite>,
    ) -> Result<&Self, Error> {
        // Get list of available gene tracks
        let sql = "SHOW TABLES";
        log::info!(
            "Database query: database=ucsc-mysql sql=\"{}\" context=find available gene tracks",
            sql
        );
        let started = Instant::now();
        let table_rows = sqlx::query(sql).fetch_all(mysql_pool).await?;
        log::info!(
            "Database query result: database=ucsc-mysql context=find available gene tracks rows={} elapsed_ms={}",
            table_rows.len(),
            started.elapsed().as_millis()
        );

        let available_tracks: Vec<String> = table_rows
            .into_iter()
            .map(|row| row.try_get::<String, usize>(0))
            .collect::<Result<Vec<String>, sqlx::Error>>()?;

        let preferred_track = get_preferred_track_name_from_vec(&available_tracks)?;

        if let Some(track_name) = preferred_track {
            self.transfer_table(mysql_pool, sqlite_transaction, &track_name)
                .await?;
        } else {
            println!("No preferred gene track found");
        }

        Ok(self)
    }

    /// Used for UCSC assembly download.
    /// Query the chromInfo table to get the genome file urls and download them.
    async fn download_genomes(
        &self,
        sqlite_transaction: &mut sqlx::Transaction<'_, Sqlite>,
    ) -> Result<(), Error> {
        println!("Downloading genome files...");

        // Query SQLite for unique fileName values from chromInfo table
        let sql =
            "SELECT DISTINCT fileName FROM chromInfo WHERE fileName IS NOT NULL AND fileName != ''";
        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=find genome files to download",
            sql
        );
        let started = Instant::now();
        let rows = sqlx::query(sql)
            .fetch_all(&mut **sqlite_transaction)
            .await?;
        log::info!(
            "Database query result: database=local-sqlite context=find genome files to download rows={} elapsed_ms={}",
            rows.len(),
            started.elapsed().as_millis()
        );

        if rows.is_empty() {
            println!("No genome files found in chromInfo table");
            return Ok(());
        }

        for row in rows {
            let file_name: String = row.try_get("fileName")?;
            let download_url = format!(
                "https://hgdownload.soe.ucsc.edu/{}",
                file_name.trim_start_matches('/')
            );

            self.download_to_directory(&download_url).await?;
        }

        println!("Genome file download completed");
        Ok(())
    }

    /// Download a file to a directory with the same filename.
    /// Skip if file already exists. Note that no cache invalidation here. TODO.
    async fn download_to_directory(&self, url: &str) -> Result<PathBuf, Error> {
        let file_name = url
            .rsplit('/')
            .next()
            .filter(|name| !name.is_empty())
            .ok_or_else(|| {
                Error::ValueError(format!("The download URL has no file name: {url}"))
            })?;
        let local_path = Path::new(&self.cache_dir).join(file_name);
        if local_path.exists() {
            println!("Already downloaded: {}", local_path.display());
            return Ok(local_path);
        }

        let client = Client::builder()
            .connect_timeout(UCSC_HTTPS_CONNECT_TIMEOUT)
            .timeout(UCSC_HTTPS_REQUEST_TIMEOUT)
            .build()?;

        println!("Downloading file: {}", local_path.display());

        log::info!(
            "HTTP request: method=GET url={} context=download file to {}",
            url,
            local_path.display()
        );
        let started = Instant::now();
        let mut response = client
            .get(url)
            .send()
            .await
            .and_then(Response::error_for_status)
            .map_err(|source| Error::UcscHttpRequestError {
                operation: "download a UCSC file",
                url: url.to_owned(),
                source,
            })?;
        log::info!(
            "HTTP response: status={} url={} context=download file elapsed_ms={}",
            response.status(),
            url,
            started.elapsed().as_millis()
        );

        let temporary_file =
            tempfile::NamedTempFile::new_in(&self.cache_dir).map_err(|source| {
                Error::FileOperationError {
                    operation: "create a temporary download in",
                    path: PathBuf::from(&self.cache_dir),
                    source,
                }
            })?;
        let (temporary_file, temporary_path) = temporary_file.into_parts();
        let mut file = tokio::fs::File::from_std(temporary_file);
        let mut downloaded_bytes = 0usize;
        while let Some(chunk) =
            response
                .chunk()
                .await
                .map_err(|source| Error::UcscHttpRequestError {
                    operation: "read a UCSC file response",
                    url: url.to_owned(),
                    source,
                })?
        {
            file.write_all(&chunk)
                .await
                .map_err(|source| Error::FileOperationError {
                    operation: "write the temporary download",
                    path: temporary_path.to_path_buf(),
                    source,
                })?;
            downloaded_bytes += chunk.len();
        }
        file.flush()
            .await
            .map_err(|source| Error::FileOperationError {
                operation: "flush the temporary download",
                path: temporary_path.to_path_buf(),
                source,
            })?;
        drop(file);
        match temporary_path.persist_noclobber(&local_path) {
            Ok(()) => {}
            Err(error) if error.error.kind() == std::io::ErrorKind::AlreadyExists => {
                log::info!(
                    "Another download completed first: url={} local_path={}",
                    url,
                    local_path.display()
                );
            }
            Err(error) => {
                return Err(Error::FileOperationError {
                    operation: "publish the completed download as",
                    path: local_path.clone(),
                    source: error.error,
                });
            }
        }
        log::debug!(
            "Downloaded HTTP response body: url={} bytes={} local_path={}",
            url,
            downloaded_bytes,
            local_path.display()
        );

        println!("Downloaded: {}", local_path.display());
        Ok(local_path)
    }
}

/// Convert BigBed files to SQLite database
pub struct BigBedConverter {}

impl BigBedConverter {
    /// Parse BigBed autosql header to sqlite schema.
    /// Bigbed autosql:
    ///   - https://www.linuxjournal.com/article/5949
    ///   - https://genome.ucsc.edu/goldenpath/help/examples/bedExample2.as
    ///
    /// Return: (field_names, field_types)
    fn get_schema(
        bigbed_reader: &mut BigBedRead<bigtools::utils::reopen::ReopenableFile>,
    ) -> Result<(Vec<String>, Vec<UCSCColumnType>), Error> {
        use bigtools::bed::autosql::parse::FieldType;
        use bigtools::bed::autosql::parse::parse_autosql;
        let autosql_string = bigbed_reader
            .autosql()?
            .ok_or(Error::IOError("Failed to parse autosql".to_string()))?;

        let mut field_names = Vec::new();
        let mut field_types = Vec::new();

        let declarations = parse_autosql(&autosql_string).unwrap();
        let declaration: &bigtools::bed::autosql::parse::Declaration = declarations.first().ok_or(
            Error::IOError("Parsing autosql declaration failed".to_string()),
        )?;

        for field in declaration.fields.iter() {
            if field.name == "chrom" || field.name == "chromStart" || field.name == "chromEnd" {
                // These are specially handled in bigtools.
                continue;
            }

            // UCSC's gene tables keep the transcript bounds in txStart and txEnd, and the coding
            // bounds in cdsStart and cdsEnd. bigBed files keep the transcript bounds in
            // chromStart and chromEnd, and the coding bounds in thickStart and thickEnd.
            field_names.push(match field.name.as_str() {
                "thickStart" => "cdsStart".to_string(),
                "thickEnd" => "cdsEnd".to_string(),
                name => name.to_string(),
            });
            field_types.push(match field.field_type {
                FieldType::Int | FieldType::Short | FieldType::Bigint => {
                    // Example: Field { field_type: Int, field_size: Some("blockCount"), name: "exonFrames", index_type: None, auto: false, comment: "\"Exon frame {0,1,2}, or -1 if no frame for exon\"" }
                    // NCBI's database did the same.
                    if field.field_size.is_none() {
                        UCSCColumnType::Int
                    } else {
                        UCSCColumnType::Blob
                    }
                }
                FieldType::Uint | FieldType::Ushort => {
                    if field.field_size.is_none() {
                        UCSCColumnType::UnsignedInt
                    } else {
                        UCSCColumnType::Blob
                    }
                }
                FieldType::Byte | FieldType::Ubyte => UCSCColumnType::Blob,
                FieldType::Double | FieldType::Float => {
                    if field.field_size.is_none() {
                        UCSCColumnType::Float
                    } else {
                        UCSCColumnType::Blob
                    }
                }
                FieldType::Char | FieldType::String | FieldType::Lstring => UCSCColumnType::String,
                // Not sure what's the best way tp interprete them. Maybe they are uncommon.
                FieldType::Enum(_) | FieldType::Set(_) | FieldType::Declaration(_, _) => {
                    UCSCColumnType::String
                }
            });
        }

        Ok((field_names, field_types))
    }

    /// Save a BigBed file to a SQLite table.
    ///
    pub async fn save_to_sqlite(
        bigbed_path: &str,
        track_name: &str,
        sqlite_pool: &Pool<Sqlite>,
    ) -> Result<(), Error> {
        println!("Converting {} BigBed file to SQLite table...", track_name);

        use bigtools::BigBedRead;

        // Open BigBed file
        let mut bigbed_reader: BigBedRead<bigtools::utils::reopen::ReopenableFile> =
            BigBedRead::open_file(bigbed_path)?;

        let (field_names, schema) = Self::get_schema(&mut bigbed_reader)?;

        // Special case:
        // For gene tracks, bigBed files store blockSizes and chromStarts, but UCSC db stores exonStarts and exonEnds.
        // Convert them to be consistent.
        let need_exon_conversion = field_names.contains(&"blockSizes".to_string())
            && field_names.contains(&"chromStarts".to_string())
            && !(field_names.contains(&"exonStarts".to_string())
                && field_names.contains(&"exonEnds".to_string()));

        let chrom_starts_field_index = field_names
            .iter()
            .position(|name| name == "chromStarts")
            .unwrap_or(0);
        let block_sizes_field_index = field_names
            .iter()
            .position(|name| name == "blockSizes")
            .unwrap_or(0);

        // Drop existing table if it exists
        let drop_sql = format!("DROP TABLE IF EXISTS {}", track_name);
        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=reset BigBed table track={} path={}",
            drop_sql,
            track_name,
            bigbed_path
        );
        let started = Instant::now();
        sqlx::query(AssertSqlSafe(drop_sql))
            .execute(sqlite_pool)
            .await?;
        log::info!(
            "Database query result: database=local-sqlite context=reset BigBed table track={} path={} elapsed_ms={}",
            track_name,
            bigbed_path,
            started.elapsed().as_millis()
        );

        // Create table with gene track schema

        let mut query = String::new();
        query.push_str("chrom TEXT, chromStart INTEGER, chromEnd INTEGER, ");
        for (i, (field_name, field_type)) in field_names.iter().zip(schema.iter()).enumerate() {
            query.push_str(&format!("{} {}", field_name, field_type.to_sqlite_type()));
            if i < field_names.len() - 1 {
                query.push_str(", ");
            }
        }

        // Gene tracks get the transcript bounds under UCSC's names too.
        let is_gene_track = field_names.contains(&"cdsStart".to_string());
        if is_gene_track {
            query.push_str(", txStart INTEGER, txEnd INTEGER");
        }
        if need_exon_conversion {
            query.push_str(", exonStarts BLOB, exonEnds BLOB");
        }

        let query_string = format!("CREATE TABLE {} ({})", track_name, query);

        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=create BigBed table track={} path={}",
            query_string,
            track_name,
            bigbed_path
        );
        let started = Instant::now();
        sqlx::query(AssertSqlSafe(query_string))
            .execute(sqlite_pool)
            .await?;
        log::info!(
            "Database query result: database=local-sqlite context=create BigBed table track={} path={} elapsed_ms={}",
            track_name,
            bigbed_path,
            started.elapsed().as_millis()
        );

        let mut transaction: sqlx::Transaction<'_, sqlx::Sqlite> = sqlite_pool.begin().await?;

        // Get all chromosomes from BigBed
        let mut record_count = 0;
        let chromosomes: Vec<(String, u32)> = bigbed_reader
            .chroms()
            .iter()
            .map(|chrom_info| (chrom_info.name.clone(), chrom_info.length))
            .collect();

        let insert_query_string = format!(
            "INSERT INTO {} ({}) VALUES ({})",
            track_name,
            "chrom, chromStart, chromEnd, ".to_string()
                + &field_names.join(", ")
                + if is_gene_track {
                    ", txStart, txEnd"
                } else {
                    ""
                }
                + if need_exon_conversion {
                    ", exonStarts, exonEnds"
                } else {
                    ""
                },
            vec![
                "?";
                field_names.len()
                    + 3
                    + if is_gene_track { 2 } else { 0 }
                    + if need_exon_conversion { 2 } else { 0 }
            ]
            .join(", ")
        );
        log::info!(
            "Database query: database=local-sqlite sql=\"{}\" context=prepare BigBed row insert track={} path={}",
            insert_query_string,
            track_name,
            bigbed_path
        );

        let started = Instant::now();
        for (chromosome_name, chromosome_length) in chromosomes {
            for interval in bigbed_reader.get_interval(&chromosome_name, 0, chromosome_length)? {
                let interval: bigtools::BedEntry = interval?;
                let fields: Vec<&str> = interval.rest.split('\t').collect();

                if fields.len() != field_names.len() {
                    return Err(Error::ValueError(format!(
                        "Expected {} fields, got {}. expected fields: {}, got fields: {}",
                        field_names.len(),
                        fields.len(),
                        field_names.join(", "),
                        fields.join("; ")
                    )));
                }

                let mut query: sqlx::query::Query<'_, Sqlite, sqlx::sqlite::SqliteArguments> =
                    sqlx::query(AssertSqlSafe(insert_query_string.as_str()));
                query = query
                    .bind(chromosome_name.clone())
                    .bind(interval.start as i64)
                    .bind(interval.end as i64);

                for (i, field) in fields.iter().enumerate() {
                    // If field emtpy, use null.
                    if field.trim().is_empty() {
                        match schema[i] {
                            UCSCColumnType::Int => {
                                query = query.bind(None::<i64>);
                            }
                            UCSCColumnType::UnsignedInt => {
                                query = query.bind(None::<i64>);
                            }
                            UCSCColumnType::Float => {
                                query = query.bind(None::<f64>);
                            }
                            UCSCColumnType::Blob => {
                                query = query.bind(None::<Vec<u8>>);
                            }
                            UCSCColumnType::String => {
                                query = query.bind(None::<String>);
                            }
                        }
                    } else {
                        match schema[i] {
                            UCSCColumnType::Int => {
                                query = query.bind(field.parse::<i64>().unwrap());
                            }
                            UCSCColumnType::UnsignedInt => {
                                query = query.bind(field.parse::<i64>().unwrap());
                            }
                            UCSCColumnType::Float => {
                                query = query.bind(field.parse::<f64>().unwrap());
                            }
                            UCSCColumnType::Blob => {
                                query = query.bind(field.as_bytes());
                            }
                            UCSCColumnType::String => {
                                query = query.bind(field.to_string());
                            }
                        }
                    }
                }

                if is_gene_track {
                    query = query.bind(interval.start as i64).bind(interval.end as i64);
                }
                // exonStarts and exonEnds calculation
                if need_exon_conversion {
                    let (exon_starts_blob, exon_ends_blob) = Self::convert_blocks_to_exons(
                        interval.start,
                        fields[block_sizes_field_index].as_bytes().to_vec(),
                        fields[chrom_starts_field_index].as_bytes().to_vec(),
                    )?;
                    query = query.bind(exon_starts_blob).bind(exon_ends_blob);
                }

                query.execute(&mut *transaction).await?;

                record_count += 1;
            }
        }

        transaction.commit().await?;
        log::info!(
            "Database batch: database=local-sqlite rows={} sql=\"{}\" context=insert BigBed rows track={} path={} elapsed_ms={}",
            record_count,
            insert_query_string,
            track_name,
            bigbed_path,
            started.elapsed().as_millis()
        );

        // Special case:
        // For gene tracks, bigBed files store blockSizes and chromStarts, but UCSC db stores exonStarts and exonEnds.
        // Convert them to be consistent.

        // if need_exon_conversion {
        //     Self::add_exon_columns(track_name, sqlite_pool).await?;
        // }

        println!(
            "Successfully converted {} records from BigBed to SQLite table '{}'",
            record_count, track_name
        );

        Ok(())
    }

    // Note: UCSC database store exon information with exonStarts and exonEnds. But the bigbed files stores blockStarts and blockSize.
    // Compute them to new columns to reduce compute at run time.
    /// Return: (exonStarts (blob), exonEnds (blob))
    fn convert_blocks_to_exons(
        chrom_start: u32,
        block_sizes_blob: Vec<u8>,
        chrom_starts_blob: Vec<u8>,
    ) -> Result<(Vec<u8>, Vec<u8>), Error> {
        let block_sizes_str = String::from_utf8(block_sizes_blob).map_err(|e| {
            Error::ValueError(format!("Failed to convert block sizes to string: {}", e))
        })?;
        let chrom_starts_str = String::from_utf8(chrom_starts_blob).map_err(|e| {
            Error::ValueError(format!("Failed to convert block starts to string: {}", e))
        })?;

        // Example block_sizes_str, chrom_starts_str:
        // 66,
        // 0,

        let block_sizes: Vec<u32> = block_sizes_str
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().parse::<u32>().unwrap())
            .collect();

        let chrom_starts: Vec<u32> = chrom_starts_str
            .split(',')
            .filter(|s| !s.trim().is_empty())
            .map(|s| s.trim().parse::<u32>().unwrap())
            .collect();

        if block_sizes.len() != chrom_starts.len() {
            return Err(Error::ValueError(
                "blockSizes and chromStarts arrays have different lengths".to_string(),
            ));
        }

        let mut exon_starts = Vec::new();
        let mut exon_ends = Vec::new();

        for (block_start, block_size) in chrom_starts.iter().zip(block_sizes.iter()) {
            let exon_start = chrom_start + *block_start;
            let exon_end = exon_start + *block_size;
            exon_starts.push(exon_start);
            exon_ends.push(exon_end);
        }

        // Convert to blob
        let exon_starts_str = exon_starts
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let exon_starts_blob = exon_starts_str.into_bytes();
        let exon_ends_str = exon_ends
            .iter()
            .map(|x| x.to_string())
            .collect::<Vec<_>>()
            .join(",");
        let exon_ends_blob = exon_ends_str.into_bytes();

        Ok((exon_starts_blob, exon_ends_blob))
    }
}

/// A parsed UCSC hub file. Example: https://hgdownload.soe.ucsc.edu/hubs/GCF/000/005/845/GCF_000005845.2/hub.txt
#[derive(Debug, Clone)]
struct UcscHub {
    hub_url: String,

    twobit_path: Option<String>,

    chrom_info_path: Option<String>,

    chrom_alias_path: Option<String>,

    track_paths: HashMap<String, String>,
}

/// Parse UCSC hub.txt files.
/// Example: https://hgdownload.soe.ucsc.edu/hubs/GCF/000/005/845/GCF_000005845.2/hub.txt
struct UcscHubFileParser {}

impl UcscHubFileParser {
    pub async fn parse_hub_file(hub_url: &str) -> Result<UcscHub, Error> {
        log::info!("HTTP request: method=GET url={hub_url} context=parse UCSC hub file");
        let started = Instant::now();
        let response = reqwest::get(hub_url).await?;
        log::info!(
            "HTTP response: status={} url={} context=parse UCSC hub file elapsed_ms={}",
            response.status(),
            hub_url,
            started.elapsed().as_millis()
        );
        let body = response.text().await?;

        let mut current_track = None; // track name of the current track block being parsed
        let mut track_paths: HashMap<String, String> = HashMap::new();
        let mut twobit_path = None;
        let mut chrom_info_path = None;
        let mut chrom_alias_path = None;

        for line in body.lines() {
            if line.is_empty() {
                current_track = None;
                continue;
            }

            let values = line.split(" ").collect::<Vec<&str>>();
            if values[0] == "track" {
                current_track = Some(values[1].to_string());
                continue;
            }

            if let Some(track_name) = &current_track {
                if values[0] == "bigDataUrl" {
                    track_paths.insert(track_name.clone(), Self::join_url(hub_url, values[1]));
                }
            } else if values[0] == "twoBitPath" {
                twobit_path = Some(Self::join_url(hub_url, values[1]));
            } else if values[0] == "chromSizes" {
                chrom_info_path = Some(Self::join_url(hub_url, values[1]));
            } else if values[0] == "chromAliasBb" {
                chrom_alias_path = Some(Self::join_url(hub_url, values[1]));
            }
        }

        Ok(UcscHub {
            hub_url: hub_url.to_string(),
            twobit_path,
            chrom_info_path,
            chrom_alias_path,
            track_paths,
        })
    }

    /// Replace the last part of the hub url with the file name
    fn join_url(hub_url: &str, file_name: &str) -> String {
        let base_url = hub_url.split("/").collect::<Vec<&str>>();
        let base_url = base_url[..base_url.len() - 1].join("/");
        let full_url = format!("{}/{}", base_url, file_name);
        full_url
    }
}

fn get_preferred_track_name_from_vec(names: &[String]) -> Result<Option<String>, Error> {
    for pref in TRACK_PREFERENCES {
        if names.contains(&pref.to_string()) {
            return Ok(Some(pref.to_string()));
        }
    }

    Ok(None)
}

#[cfg(test)]
mod tests {
    use super::*;
    use rstest::rstest;

    #[rstest]
    #[case(b"42", UCSCColumnType::UnsignedInt, UCSCFieldValue::Integer(Some(42)))]
    #[case(
        b"-42",
        UCSCColumnType::Int,
        UCSCFieldValue::Integer(Some(-42))
    )]
    #[case(b"3.5", UCSCColumnType::Float, UCSCFieldValue::Float(Some(3.5)))]
    #[case(
        b"data",
        UCSCColumnType::Blob,
        UCSCFieldValue::Blob(Some(b"data".to_vec()))
    )]
    #[case(
        b"chr1",
        UCSCColumnType::String,
        UCSCFieldValue::String(Some("chr1".to_owned()))
    )]
    fn parses_valid_https_fields(
        #[case] field: &[u8],
        #[case] column_type: UCSCColumnType,
        #[case] expected: UCSCFieldValue,
    ) {
        assert_eq!(
            parse_https_field(field, column_type, "chromInfo", "chrom", 3).unwrap(),
            expected
        );
    }

    #[rstest]
    #[case(b"\\N", UCSCColumnType::UnsignedInt, UCSCFieldValue::Integer(None))]
    #[case(b"\\N", UCSCColumnType::Float, UCSCFieldValue::Float(None))]
    #[case(b"\\N", UCSCColumnType::Blob, UCSCFieldValue::Blob(None))]
    #[case(b"\\N", UCSCColumnType::String, UCSCFieldValue::String(None))]
    fn parses_null_https_fields(
        #[case] field: &[u8],
        #[case] column_type: UCSCColumnType,
        #[case] expected: UCSCFieldValue,
    ) {
        assert_eq!(
            parse_https_field(field, column_type, "chromInfo", "chrom", 3).unwrap(),
            expected
        );
    }

    #[rstest]
    #[case(b"\xff", UCSCColumnType::String, "is not UTF-8")]
    #[case(b"not-a-number", UCSCColumnType::UnsignedInt, "is not an integer")]
    #[case(b"not-a-number", UCSCColumnType::Float, "is not a number")]
    fn rejects_invalid_https_fields(
        #[case] field: &[u8],
        #[case] column_type: UCSCColumnType,
        #[case] expected_message: &str,
    ) {
        let error = parse_https_field(field, column_type, "chromInfo", "chrom", 3)
            .unwrap_err()
            .to_string();

        assert!(error.contains(expected_message), "{error}");
    }

    #[test]
    fn rejects_an_incorrect_https_column_count() {
        let error = validate_https_column_count(2, 3, "chromInfo", 3)
            .unwrap_err()
            .to_string();

        assert_eq!(
            error,
            "Parsing error: The UCSC chromInfo dump has 2 columns on row 3; expected 3."
        );
    }
}
