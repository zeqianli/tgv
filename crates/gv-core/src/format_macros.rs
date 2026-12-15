macro_rules! formats {
    (@index) => { IndexRequirement::None };
    (@index None) => { IndexRequirement::None };
    (@index BuiltIn) => { IndexRequirement::BuiltIn };
    (@index Required([$($ext:literal),+ $(,)?])) => { IndexRequirement::Required(&[$($ext),+]) };
    (@index Optional([$($ext:literal),+ $(,)?])) => { IndexRequirement::Optional(&[$($ext),+]) };
    (@remote) => { RemoteSupport::LocalOnly };
    (@remote $remote:ident) => { RemoteSupport::$remote };
    (@edit) => { EditSupport::ReadOnly };
    (@edit $edit:ident) => { EditSupport::$edit };
    (@description) => { "" };
    (@description $description:literal) => { $description };
    ($(
        $variant:ident($name:literal, $category:ident, [$($ext:literal),+ $(,)?]) {
            $(index: $index_kind:ident $(($index_args:tt))?,)?
            $(remote: $remote:ident,)?
            $(edit: $edit:ident,)?
            $(description: $description:literal,)?
        }
    )*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum FileFormat {
            $($variant),*
        }

        impl FileFormat {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            pub const fn spec(self) -> FormatSpec {
                match self {
                    $(Self::$variant => FormatSpec {
                        format: Self::$variant,
                        name: $name,
                        category: FormatCategory::$category,
                        extensions: &[$($ext),+],
                        index: formats!(@index $($index_kind $(($index_args))?)?),
                        remote: formats!(@remote $($remote)?),
                        edit: formats!(@edit $($edit)?),
                        description: formats!(@description $($description)?),
                    }),*
                }
            }
        }
    };
}

pub(crate) use formats;
