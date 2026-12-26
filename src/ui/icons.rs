//! Hand-picked Phosphor 2.1.1 glyphs (see assets/phosphor/LICENSE).
macro_rules! icons {
    ($($name:ident => $file:literal),+ $(,)?) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq)]
        #[allow(dead_code)]
        pub enum Icon { $($name),+ }
        impl Icon {
            pub fn path(self) -> &'static str {
                match self { $(Self::$name => concat!("phosphor/", $file, ".svg")),+ }
            }
        }
        pub fn load(path: &str) -> Option<&'static [u8]> {
            match path {
                $(concat!("phosphor/", $file, ".svg") => Some(include_bytes!(concat!("../../assets/phosphor/", $file, ".svg"))),)+
                _ => None,
            }
        }
    };
}

icons! {
    Traffic => "plugs-connected-duotone",
    Compose => "paper-plane-tilt-duotone",
    Rules => "git-branch-duotone",
    Compare => "arrows-split-duotone",
    Settings => "sliders-horizontal-duotone",
    Search => "magnifying-glass-bold",
    Funnel => "funnel-duotone",
    Collapse => "sidebar-simple-duotone",
    Play => "play-fill",
    Pause => "pause-fill",
    Trash => "trash-simple-duotone",
    Copy => "copy-duotone",
    Export => "export-duotone",
    Pin => "push-pin-duotone",
    Shield => "shield-check-duotone",
    Globe => "globe-duotone",
    Terminal => "terminal-window-duotone",
    Code => "code-duotone",
    Brackets => "brackets-curly-duotone",
    Clock => "clock-duotone",
    Bolt => "lightning-duotone",
    Check => "check-bold",
    CheckCircle => "check-circle-duotone",
    Warning => "warning-circle-duotone",
    Info => "info-duotone",
    X => "x-bold",
    Plus => "plus-bold",
    Refresh => "arrows-clockwise-bold",
    Sun => "sun-duotone",
    Moon => "moon-duotone",
    Monitor => "desktop-duotone",
    Palette => "palette-duotone",
    Network => "share-network-duotone",
    Eye => "eye-duotone",
    EyeOff => "eye-slash-duotone",
    Rocket => "rocket-launch-duotone",
    List => "list-bold",
    Branch => "tree-structure-duotone",
    File => "file-text-duotone",
    Key => "key-duotone",
    Up => "caret-up-bold",
    Down => "caret-down-bold",
    Right => "caret-right-bold",
    Wifi => "wifi-high-duotone",
    ArrowUp => "arrow-up-bold",
    ArrowDown => "arrow-down-bold",
    Edit => "pencil-simple-duotone",
    Paste => "clipboard-text-duotone",
}
