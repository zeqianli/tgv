macro_rules! bindings {
    ($name:ident {
        $($action:ident $(($amount:ident: $ty:ty = $value:literal))?
            $([$first:expr $(, $second:expr)?])+ => $description:expr,)*
    }) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum $name {
            $($action $(($ty))?),*
        }

        impl BindingAction for $name {
            fn description(self) -> String {
                match self {
                    $(Self::$action $(($amount))? => String::from($description)),*
                }
            }
        }

        impl $name {
            pub const ALL: &'static [Binding<Self>] = &[
                $(Binding {
                    keys: &[$(&[$first $(, $second)?]),+],
                    action: Self::$action $(($value))?,
                }),*
            ];

            pub(crate) fn lookup(keys: &[Key]) -> Option<Self> {
                Self::ALL.iter().find(|binding| binding.keys.contains(&keys)).map(|binding| binding.action)
            }
        }
    };
}

macro_rules! commands {
    (@handler Simple: $action:expr) => { Handler::Simple(|| Action::from($action)) };
    (@handler $args:ident: $make:expr) => { Handler::$args(|arg| Action::from(($make)(arg))) };
    (@case) => { false };
    (@case $ignore_case:literal) => { $ignore_case };
    ($(
        $variant:ident($name:literal $(, $alias:literal)*) {
            $(ignore_case: $ignore_case:literal,)?
            description: $description:literal,
            $(examples: [$($example:literal),*],)?
            handler: $kind:ident($make:expr),
        }
    )*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum Command {
            $($variant),*
        }

        impl Command {
            pub const ALL: &'static [Self] = &[$(Self::$variant),*];

            pub const fn spec(self) -> CommandSpec {
                match self {
                    $(Self::$variant => CommandSpec {
                        name: $name,
                        aliases: &[$($alias),*],
                        ignore_case: commands!(@case $($ignore_case)?),
                        description: $description,
                        examples: &[$($($example),*)?],
                        handler: commands!(@handler $kind: $make),
                    }),*
                }
            }
        }
    };
}

macro_rules! search_forms {
    ($($form:ident($syntax:literal, $description:literal, $($example:literal),+ $(,)?),)*) => {
        #[derive(Clone, Copy, Debug, Eq, PartialEq)]
        pub enum SearchForm { $($form),* }

        impl SearchForm {
            pub const ALL: &'static [SearchSpec] = &[$(SearchSpec {
                form: Self::$form,
                syntax: $syntax,
                description: $description,
                examples: &[$($example),+],
            }),*];
        }
    };
}

pub(crate) use {bindings, commands, search_forms};
