use thiserror::Error;

#[derive(Debug, Error)]
pub enum Error {
    #[error("I/O 错误：{0}")]
    Io(#[from] std::io::Error),

    #[error("容器格式无效：{0}")]
    InvalidContainer(&'static str),

    #[error("密钥文件无效：{0}")]
    InvalidKey(&'static str),

    #[error("口令错误，或身份文件已损坏")]
    WrongPassphrase,

    #[error("文件中没有属于该身份的密钥槽")]
    NoMatchingKey,

    #[error("认证失败：密钥不匹配，或头部/清单/内容已被篡改")]
    Authentication,

    #[error("不支持的文件类型")]
    Unsupported,

    #[error("内容超过允许的大小上限")]
    TooLarge,

    #[error("输出文件已存在（使用 --force 覆盖）")]
    AlreadyExists,

    #[error("输入与输出不能是同一个文件")]
    SamePath,

    #[error("{0}")]
    Other(&'static str),
}

pub type Result<T> = std::result::Result<T, Error>;
