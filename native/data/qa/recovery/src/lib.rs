//! Local, test-only rehearsal of signed updates. No network or production trust roots.
#![forbid(unsafe_code)]
pub const CHANNEL: &str = "zhi-isolated-qa";

mod manager;
mod signed;
pub use manager::{Decision, Launch, Manager};
pub use signed::{Digest, Manifest, Offer, Release, inventory, keypair};

#[derive(Debug, thiserror::Error)]
pub enum Error {
    #[error("更新来源、通道、平台或版本不匹配")]
    Target,
    #[error("包签名无效")]
    Signature,
    #[error("更新已过期或尚未生效")]
    Expired,
    #[error("禁止降级或重放")]
    Downgrade,
    #[error("包文件或内核资源不完整")]
    Integrity,
    #[error("资料已变化，原组合保持不变")]
    Changed,
    #[error("检测到越界路径、外部引用或重复文件")]
    UnsafePath,
    #[error("可用空间不足")]
    Space,
    #[error("没有已准备的候选组合")]
    Missing,
    #[error("尚有一次待核对的切换")]
    Busy,
    #[error("试启动未通过")]
    Boot,
    #[error("资料核对失败")]
    Data(#[from] zhi_data::Error),
    #[error("本地文件操作失败")]
    Io(#[from] std::io::Error),
    #[error("清单格式错误")]
    Format(#[from] serde_json::Error),
}
pub type Result<T> = std::result::Result<T, Error>;
