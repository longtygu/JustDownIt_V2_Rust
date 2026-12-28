use serde::{Deserialize, Deserializer, Serialize, Serializer};

use crate::error::CoreError;

macro_rules! v027_enum {
    (
        $(#[$meta:meta])*
        pub enum $name:ident {
            $($variant:ident = $val:expr),* $(,)?
        }
    ) => {
        $(#[$meta])*
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        #[repr(i32)]
        pub enum $name {
            $($variant = $val),*
        }

        impl $name {
            pub const fn as_i32(self) -> i32 {
                self as i32
            }

            pub const fn as_str(self) -> &'static str {
                match self {
                    $(Self::$variant => stringify!($variant)),*
                }
            }
        }

        impl TryFrom<i32> for $name {
            type Error = CoreError;

            fn try_from(value: i32) -> Result<Self, Self::Error> {
                match value {
                    $($val => Ok(Self::$variant),)*
                    _ => Err(CoreError::InvalidEnumDiscriminant {
                        enum_name: stringify!($name),
                        value,
                    }),
                }
            }
        }

        impl Serialize for $name {
            fn serialize<S: Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                serializer.serialize_i32(self.as_i32())
            }
        }

        impl<'de> Deserialize<'de> for $name {
            fn deserialize<D: Deserializer<'de>>(deserializer: D) -> Result<Self, D::Error> {
                struct Visitor;
                impl<'de> serde::de::Visitor<'de> for Visitor {
                    type Value = $name;

                    fn expecting(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
                        write!(f, "integer or variant name for {}", stringify!($name))
                    }

                    fn visit_i64<E: serde::de::Error>(self, v: i64) -> Result<Self::Value, E> {
                        let iv = i32::try_from(v).map_err(E::custom)?;
                        $name::try_from(iv).map_err(E::custom)
                    }

                    fn visit_u64<E: serde::de::Error>(self, v: u64) -> Result<Self::Value, E> {
                        let iv = i32::try_from(v).map_err(E::custom)?;
                        $name::try_from(iv).map_err(E::custom)
                    }

                    fn visit_str<E: serde::de::Error>(self, v: &str) -> Result<Self::Value, E> {
                        match v {
                            $(s if s.eq_ignore_ascii_case(stringify!($variant)) => Ok($name::$variant),)*
                            other => Err(E::custom(format!("unknown {} variant: {other}", stringify!($name)))),
                        }
                    }
                }
                deserializer.deserialize_any(Visitor)
            }
        }
    };
}

v027_enum! {
    pub enum DownloadProtocol {
        Http = 0,
        Ftp = 1,
        Sftp = 2,
        Media = 3,
        Torrent = 4,
    }
}

v027_enum! {
    pub enum DownloadStatus {
        Queued = 0,
        Probing = 1,
        Downloading = 2,
        Paused = 3,
        Verifying = 4,
        PostProcessing = 5,
        Seeding = 6,
        Completed = 7,
        Failed = 8,
        Canceled = 9,
    }
}

v027_enum! {
    pub enum ChunkState {
        Pending = 0,
        Active = 1,
        Completed = 2,
        Failed = 3,
    }
}

v027_enum! {
    pub enum AuthType {
        None = 0,
        Basic = 1,
        Bearer = 2,
        FtpCredentials = 3,
        SshKey = 4,
    }
}

v027_enum! {
    pub enum ProxyType {
        None = 0,
        Http = 1,
        Https = 2,
        Socks5 = 3,
    }
}

v027_enum! {
    pub enum HashAlgorithmType {
        Md5 = 0,
        Sha1 = 1,
        Sha256 = 2,
        Sha512 = 3,
    }
}

v027_enum! {
    pub enum PostCompletionAction {
        None = 0,
        Shutdown = 1,
        Hibernate = 2,
    }
}

v027_enum! {
    pub enum CategoryRuleType {
        Extension = 0,
        RegexFilename = 1,
        RegexDomain = 2,
    }
}

v027_enum! {
    pub enum DownloadPerformanceMode {
        Eco = 0,
        Balance = 1,
        Turbo = 2,
        Heavy24x7 = 3,
        Auto = 4,
    }
}

v027_enum! {
    pub enum PostProcessActionType {
        ConvertMedia = 0,
        MoveToDirectory = 1,
        ExtractArchive = 2,
        RunCommand = 3,
    }
}

impl std::fmt::Display for PostProcessActionType {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(self.as_str())
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PowerSource {
    Ac,
    Battery,
    Unknown,
}
