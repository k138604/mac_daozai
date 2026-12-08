//! 系统凭据读写的薄封装：生产用 keyring（Windows 凭据管理器 / macOS 钥匙串），
//! 测试用进程内共享的键值表，避免无头环境写真实钥匙串失败，同时保留 save→load 语义。

use std::sync::OnceLock;

/// 写入凭据。`service` 区分业务（邮箱 / 日历 / 额度 / 天气），`account` 是账号标识。
pub fn write(service: &str, account: &str, password: &str) -> Result<(), String> {
    #[cfg(test)]
    {
        store().insert(key(service, account), password.to_owned());
        Ok(())
    }
    #[cfg(not(test))]
    {
        keyring::Entry::new(service, account)
            .map_err(|e| e.to_string())?
            .set_password(password)
            .map_err(|e| e.to_string())
    }
}

/// 读取凭据。找不到时返回 Err，调用方按各自文案提示。
pub fn read(service: &str, account: &str) -> Result<String, String> {
    #[cfg(test)]
    {
        store().get(&key(service, account)).cloned().ok_or_else(|| "no entry".to_owned())
    }
    #[cfg(not(test))]
    {
        keyring::Entry::new(service, account)
            .map_err(|e| e.to_string())?
            .get_password()
            .map_err(|e| e.to_string())
    }
}

/// 删除凭据，失败静默（退出 / 清理路径不阻塞用户）。
pub fn remove(service: &str, account: &str) {
    #[cfg(test)]
    {
        store().remove(&key(service, account));
    }
    #[cfg(not(test))]
    {
        if let Ok(entry) = keyring::Entry::new(service, account) {
            let _ = entry.delete_credential();
        }
    }
}

#[cfg(test)]
fn key(service: &str, account: &str) -> String {
    format!("{service}\u{0}{account}")
}

/// 测试期共享凭据表。单个用例 panic 导致 Mutex 中毒时取回内部数据，避免污染其余用例。
#[cfg(test)]
fn store() -> std::sync::MutexGuard<'static, std::collections::HashMap<String, String>> {
    static STORE: OnceLock<std::sync::Mutex<std::collections::HashMap<String, String>>> = OnceLock::new();
    STORE.get_or_init(Default::default).lock().unwrap_or_else(|e| e.into_inner())
}
