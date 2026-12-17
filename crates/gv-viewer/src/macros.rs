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
    (@priority) => { 0usize };
    (@priority $priority:expr) => { $priority };
    ($(
        $variant:ident($name:literal $(, $alias:literal)*) {
            $(priority: $priority:expr,)?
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
            pub const ALL: &'static [Self] = {
                const COUNT: usize = (&[$(Command::$variant),*] as &[Command]).len();
                const SORTED: [Command; COUNT] = {
                    let mut entries: [(Command, usize); COUNT] = [
                        $((Command::$variant, commands!(@priority $($priority)?))),*
                    ];
                    let mut i = 1;
                    while i < COUNT {
                        let mut j = i;
                        while j > 0 && entries[j].1 > entries[j - 1].1 {
                            let tmp = entries[j];
                            entries[j] = entries[j - 1];
                            entries[j - 1] = tmp;
                            j -= 1;
                        }
                        i += 1;
                    }
                    let mut sorted: [Command; COUNT] = [$(Command::$variant),*];
                    let mut k = 0;
                    while k < COUNT {
                        sorted[k] = entries[k].0;
                        k += 1;
                    }
                    sorted
                };
                &SORTED
            };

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

macro_rules! panel_spec {
    (title: $title:literal $(,)?) => {
        PanelSpec {
            title: $title,
            gui_description: None,
            tui_description: None,
        }
    };
    (title: $title:literal, gui_description: $gui:literal $(,)?) => {
        PanelSpec {
            title: $title,
            gui_description: Some($gui),
            tui_description: None,
        }
    };
    (title: $title:literal, tui_description: $tui:literal $(,)?) => {
        PanelSpec {
            title: $title,
            gui_description: None,
            tui_description: Some($tui),
        }
    };
    (title: $title:literal, gui_description: $gui:literal, tui_description: $tui:literal $(,)?) => {
        PanelSpec {
            title: $title,
            gui_description: Some($gui),
            tui_description: Some($tui),
        }
    };
}

macro_rules! layout_areas {
    (@spec { panel: None, }) => { None };
    (@spec { $($spec:tt)+ }) => { Some(panel_spec! { $($spec)+ }) };
    ($($area:ident $(($payload:ty))? { $($spec:tt)+ })+) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, strum::EnumDiscriminants)]
        #[strum_discriminants(name(AreaKind), derive(Hash, serde::Serialize, serde::Deserialize))]
        pub enum AreaType {
            $($area $(($payload))?),+
        }

        impl AreaKind {
            pub const ALL: &'static [Self] = &[$(Self::$area),+];

            pub const fn panel_spec(self) -> Option<PanelSpec> {
                match self {
                    $(Self::$area => layout_areas!(@spec { $($spec)+ })),+
                }
            }
        }
    };
}

pub(crate) use {bindings, commands, layout_areas, panel_spec, search_forms};
