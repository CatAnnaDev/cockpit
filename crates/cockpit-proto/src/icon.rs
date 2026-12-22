use serde::{Deserialize, Serialize};

macro_rules! icons {
    ($($name:ident)*) => {
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Serialize, Deserialize)]
        #[serde(rename_all = "kebab-case")]
        pub enum Icon {
            $($name,)*
        }

        impl Icon {
            pub const ALL: &[Self] = &[$(Self::$name,)*];

            pub fn name(self) -> &'static str {
                match self {
                    $(Self::$name => stringify!($name),)*
                }
            }
        }
    };
}

icons! {
    Play Pause Next Previous Volume Mute Mic MicOff Lock
    Power Moon Sun Lamp Camera Folder File Terminal Globe
    Search Copy Paste Cut Undo Redo Save Trash Plus
    Minus Close Check Up Down Left Right Home Gear
    Mail Chat Phone Video Code Bug Refresh Star Heart
    Bolt Grid Window Screen Edit Bell Clock Eye
}
