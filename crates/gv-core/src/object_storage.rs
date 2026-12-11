//! Reading track files from S3 through OpenDAL.
//!
//! Every request names the object it reads and what the object is for, so a failure says
//! whether the data file, its index, or its header could not be read.

use crate::{error::Error, settings::expand_tilde};
use noodles::{csi, csi::BinningIndex, tabix};
use opendal::{FuturesAsyncReader, Operator, services};
use std::path::Path;
use tokio_util::compat::{Compat, FuturesAsyncReadCompatExt};

async fn aws_config_region() -> Option<String> {
    let config_path = std::env::var("AWS_CONFIG_FILE")
        .ok()
        .filter(|path| !path.is_empty())
        .unwrap_or_else(|| "~/.aws/config".to_owned());
    let contents = tokio::fs::read_to_string(expand_tilde(&config_path).as_ref())
        .await
        .ok()?;
    let profile = std::env::var("AWS_PROFILE")
        .or_else(|_| std::env::var("AWS_DEFAULT_PROFILE"))
        .ok()
        .filter(|profile| !profile.is_empty())
        .unwrap_or_else(|| "default".to_owned());
    let mut in_section = false;
    for raw_line in contents.lines() {
        let line = raw_line.trim();
        if line.is_empty() || line.starts_with('#') || line.starts_with(';') {
            continue;
        }
        if let Some(section) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            let section = section.trim();
            in_section = if profile == "default" {
                section == "default"
            } else {
                section
                    .strip_prefix("profile")
                    .map(str::trim)
                    .is_some_and(|name| name == profile)
            };
            continue;
        }
        if in_section
            && let Some((key, value)) = line.split_once('=')
            && key.trim() == "region"
        {
            let value = value.trim();
            if !value.is_empty() {
                return Some(value.to_owned());
            }
        }
    }
    None
}

/// An object in an S3 bucket, parsed from an `s3://<bucket>/<key>` URL.
#[derive(Debug, Clone)]
pub struct S3Object {
    pub url: String,
    pub bucket: String,
    pub key: String,
}

impl S3Object {
    pub fn parse(url: &str) -> Result<Self, Error> {
        let invalid = |reason| Error::InvalidObjectUrl {
            url: url.to_owned(),
            reason,
        };
        let rest = url
            .strip_prefix("s3://")
            .ok_or_else(|| invalid("only s3:// URLs are supported"))?;
        let (bucket, key) = rest
            .split_once('/')
            .ok_or_else(|| invalid("the URL has no object key"))?;
        if bucket.is_empty() {
            return Err(invalid("the URL has no bucket"));
        }
        if key.is_empty() {
            return Err(invalid("the URL has no object key"));
        }
        Ok(Self {
            url: url.to_owned(),
            bucket: bucket.to_owned(),
            key: key.to_owned(),
        })
    }

    /// The object whose URL is this one's with `suffix` appended, such as an index.
    pub fn with_suffix(&self, suffix: &str) -> Self {
        Self {
            url: format!("{}{suffix}", self.url),
            bucket: self.bucket.clone(),
            key: format!("{}{suffix}", self.key),
        }
    }

    pub async fn operator(&self) -> Result<Operator, Error> {
        opendal::install_default();
        let default_region = aws_config_region()
            .await
            .unwrap_or_else(|| "us-east-1".to_owned());
        let builder = services::S3::default()
            .bucket(&self.bucket)
            .default_region(&default_region);
        Operator::new(builder).map_err(|source| Error::ObjectStorage {
            operation: "configure S3 access for",
            url: self.url.clone(),
            source: Box::new(source),
        })
    }

    /// Opens a seekable reader over the whole object. `operation` describes the read for
    /// logs and errors, such as "read the BAM index".
    pub async fn open_read(
        &self,
        operator: &Operator,
        operation: &'static str,
    ) -> Result<Compat<FuturesAsyncReader>, Error> {
        self.log_request(operation);
        let error = |source| Error::ObjectStorage {
            operation,
            url: self.url.clone(),
            source: Box::new(source),
        };
        Ok(operator
            .reader(&self.key)
            .await
            .map_err(error)?
            .into_futures_async_read(..)
            .await
            .map_err(error)?
            .compat())
    }

    /// Reads the whole object into memory.
    pub async fn read_all(
        &self,
        operator: &Operator,
        operation: &'static str,
    ) -> Result<Vec<u8>, Error> {
        self.log_request(operation);
        operator
            .read(&self.key)
            .await
            .map(|buffer| buffer.to_vec())
            .map_err(|source| Error::ObjectStorage {
                operation,
                url: self.url.clone(),
                source: Box::new(source),
            })
    }

    /// Whether the object exists. Errors other than a missing object, such as denied access,
    /// are reported rather than read as a missing object.
    pub async fn exists(
        &self,
        operator: &Operator,
        operation: &'static str,
    ) -> Result<bool, Error> {
        self.log_request(operation);
        operator
            .exists(&self.key)
            .await
            .map_err(|source| Error::ObjectStorage {
                operation,
                url: self.url.clone(),
                source: Box::new(source),
            })
    }

    /// Wraps an error from reading or parsing the object's contents.
    pub fn read_error(&self, operation: &'static str) -> impl Fn(std::io::Error) -> Error {
        let url = self.url.clone();
        move |source| Error::ObjectStorageRead {
            operation,
            url: url.clone(),
            source,
        }
    }

    fn log_request(&self, operation: &str) {
        log::info!(
            "Object storage request: object_url={} bucket={} key={} context={operation}",
            self.url,
            self.bucket,
            self.key,
        );
    }
}

pub fn read_local_tabix_or_csi_index(path: &str) -> Result<Option<Box<dyn BinningIndex>>, Error> {
    let tbi = format!("{path}.tbi");
    if Path::new(&tbi).exists() {
        return Ok(Some(Box::new(tabix::fs::read(tbi)?)));
    }
    let csi = format!("{path}.csi");
    if Path::new(&csi).exists() {
        return Ok(Some(Box::new(csi::fs::read(csi)?)));
    }
    Ok(None)
}

/// Reads the tabix index next to a bgzipped object, or its CSI index when there is no tabix
/// index. `None` when neither exists.
pub async fn read_tabix_or_csi_index(
    data: &S3Object,
    operator: &Operator,
) -> Result<Option<Box<dyn BinningIndex + Send + Sync>>, Error> {
    const READ: &str = "read the tabix index";
    let tbi = data.with_suffix(".tbi");
    if tbi.exists(operator, "check for the tabix index").await? {
        let index = tabix::r#async::io::Reader::new(tbi.open_read(operator, READ).await?)
            .read_index()
            .await
            .map_err(tbi.read_error(READ))?;
        return Ok(Some(Box::new(index)));
    }
    read_csi_index(data, operator).await
}

/// Reads the CSI index next to an object. `None` when it doesn't exist.
pub async fn read_csi_index(
    data: &S3Object,
    operator: &Operator,
) -> Result<Option<Box<dyn BinningIndex + Send + Sync>>, Error> {
    const READ: &str = "read the CSI index";
    let csi = data.with_suffix(".csi");
    if !csi.exists(operator, "check for the CSI index").await? {
        return Ok(None);
    }
    let index = csi::r#async::io::Reader::new(csi.open_read(operator, READ).await?)
        .read_index()
        .await
        .map_err(csi.read_error(READ))?;
    Ok(Some(Box::new(index)))
}

/// The contig names in an index's header, which region queries must use.
pub fn index_contigs(index: &dyn BinningIndex) -> Vec<String> {
    index
        .header()
        .map(|header| {
            header
                .reference_sequence_names()
                .iter()
                .map(|name| name.to_string())
                .collect()
        })
        .unwrap_or_default()
}
