type Result<T> = std::result::Result<T, String>;
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Intent {
    Create,
    Read,
    Update,
    Delete,
    Execute,
    Control,
}
impl Intent {
    pub fn parse(s: &str) -> Result<Self> {
        match s {
            "create" => Ok(Self::Create),
            "read" => Ok(Self::Read),
            "update" => Ok(Self::Update),
            "delete" => Ok(Self::Delete),
            "execute" => Ok(Self::Execute),
            "control" => Ok(Self::Control),
            _ => Err("invalid intent".into()),
        }
    }
    pub fn name(self) -> &'static str {
        match self {
            Self::Create => "create",
            Self::Read => "read",
            Self::Update => "update",
            Self::Delete => "delete",
            Self::Execute => "execute",
            Self::Control => "control",
        }
    }
    pub fn root(self) -> &'static str {
        match self {
            Self::Create | Self::Read | Self::Update | Self::Delete => "io",
            _ => "action",
        }
    }
}
