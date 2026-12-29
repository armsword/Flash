//! The interactive connection is independent of Git and of the run store.
//! Only the public model configuration may cross the boundary into a Spec.
use crate::model::{Chat, Config, codex};
use anyhow::{Context, Result, bail, ensure};
use serde::{Deserialize, Serialize};
use std::{
    env,
    fs::{self, DirBuilder, File, OpenOptions},
    io::{Read, Write},
    os::unix::fs::{DirBuilderExt, OpenOptionsExt, PermissionsExt},
    path::{Path, PathBuf},
};
use tempfile::NamedTempFile;

pub const DEEPSEEK: &str = "https://api.deepseek.com";
pub const OPENAI: &str = "https://api.openai.com/v1";

#[derive(Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Auth {
    None,
    Environment,
    Saved,
    Session,
    #[serde(rename = "chatgpt")]
    ChatGpt,
}

#[derive(Serialize, Deserialize)]
struct Settings {
    config: Config,
    auth: Auth,
    endpoint: String,
    #[cfg(not(target_os = "macos"))]
    #[serde(default, skip_serializing_if = "Option::is_none")]
    key: Option<String>,
}

// Deliberately no Debug or Serialize implementation.
#[derive(Clone)]
pub struct Profile {
    config: Config,
    auth: Auth,
    key: Option<String>,
}

fn directory(home: &Path) -> Result<PathBuf> {
    ensure!(home.is_absolute(), "需要绝对路径作为 FLASH_HOME");
    let dir = home.join("settings");
    DirBuilder::new().recursive(true).mode(0o700).create(&dir)?;
    let meta = fs::symlink_metadata(&dir)?;
    ensure!(
        meta.is_dir() && meta.permissions().mode() & 0o077 == 0,
        "模型配置目录需要 0700 权限"
    );
    Ok(dir)
}

fn vendor(config: &Config) -> Option<&'static str> {
    match config
        .endpoint()
        .ok()?
        .origin()
        .ascii_serialization()
        .as_str()
    {
        DEEPSEEK => Some("DEEPSEEK_API_KEY"),
        "https://api.openai.com" => Some("OPENAI_API_KEY"),
        _ => None,
    }
}

/// Only use a generic environment key at the URL explicitly paired with it.
pub fn environment(config: &Config) -> Option<&'static str> {
    let present = |name: &str| env::var(name).is_ok_and(|v| !v.is_empty());
    if let Some(name) = vendor(config).filter(|name| present(name)) {
        return Some(name);
    }
    let base = env::var("FLASH_BASE_URL").ok()?;
    let original = Config {
        base_url: base,
        ..config.clone()
    };
    (config.endpoint().ok()? == original.endpoint().ok()? && present("FLASH_API_KEY"))
        .then_some("FLASH_API_KEY")
}

#[cfg(target_os = "macos")]
const SERVICE: &str = "com.github.armsword.flash";

#[cfg(target_os = "macos")]
fn account(dir: &Path, endpoint: &str) -> String {
    format!(
        "{} · {}",
        endpoint,
        &crate::workspace::digest(dir.as_os_str().as_encoded_bytes())[..12]
    )
}

impl Profile {
    pub fn new(config: Config, auth: Auth, key: Option<String>) -> Result<Self> {
        config.endpoint()?;
        ensure!(
            !config.model.chars().any(char::is_control) && config.model.len() <= 512,
            "模型 ID 无效"
        );
        ensure!(
            (config.base_url == codex::ENDPOINT) == (auth == Auth::ChatGpt),
            "ChatGPT 登录与服务地址不匹配"
        );
        let key = match auth {
            Auth::ChatGpt => {
                ensure!(key.is_none(), "ChatGPT 登录不能保存 API Key");
                None
            }
            Auth::Environment => Some(env::var(
                environment(&config).context("未找到对应服务的环境变量")?,
            )?),
            Auth::None => {
                ensure!(vendor(&config).is_none(), "请输入 API Key");
                None
            }
            Auth::Saved | Auth::Session => Some(key.context("请输入 API Key")?),
        };
        if let Some(s) = &key {
            ensure!(
                (1..=8192).contains(&s.len()) && s.bytes().all(|b| b.is_ascii_graphic()),
                "API Key 包含空格或无效字符"
            );
        }
        Ok(Self { config, auth, key })
    }

    pub fn chatgpt(model: String) -> Result<Self> {
        Self::new(
            Config {
                base_url: codex::ENDPOINT.into(),
                model,
                request_timeout: crate::model::default_request_timeout(),
                reasoning_effort: None,
                max_output_tokens: None,
                structured: false,
            },
            Auth::ChatGpt,
            None,
        )
    }

    /// Bind the override to the chosen model before it enters settings or a run.
    pub fn chatgpt_choice(model: &codex::ModelOption, effort: Option<&str>) -> Result<Self> {
        let mut profile = Self::chatgpt(model.id.clone())?;
        profile.config.reasoning_effort = model.effort(effort)?;
        Ok(profile)
    }

    pub fn config(&self) -> &Config {
        &self.config
    }
    pub fn auth(&self) -> Auth {
        self.auth
    }

    pub fn with_model(&self, config: Config) -> Result<Self> {
        ensure!(
            self.config.endpoint()? == config.endpoint()?,
            "地址已变更，请重新输入密钥"
        );
        Self::new(config, self.auth, self.key.clone())
    }

    pub fn client(&self) -> Result<Chat> {
        Chat::new(self.config.clone(), self.key.clone())
    }

    pub fn connect(&self, home: &Path) -> Result<Chat> {
        if self.auth == Auth::ChatGpt {
            Chat::managed(home, &self.config)
        } else {
            self.client()
        }
    }

    /// Logging out of ChatGPT must leave any currently selected API profile alone.
    pub fn forget_chatgpt(home: &Path) -> Result<()> {
        if Self::load(home)?.is_some_and(|p| p.auth == Auth::ChatGpt) {
            fs::remove_file(directory(home)?.join("model.json"))?;
        }
        Ok(())
    }

    pub fn save(&self, home: &Path) -> Result<()> {
        if self.auth == Auth::Session {
            return Ok(());
        }
        let dir = directory(home)?;
        let endpoint = self.config.endpoint()?.to_string();
        let mut file = NamedTempFile::new_in(&dir)?;
        file.as_file()
            .set_permissions(fs::Permissions::from_mode(0o600))?;
        #[cfg(target_os = "macos")]
        if self.auth == Auth::Saved {
            security_framework::passwords::set_generic_password(
                SERVICE,
                &account(&dir, &endpoint),
                self.key.as_ref().context("需要密钥")?.as_bytes(),
            )
            .context("无法写入 macOS 钥匙串。可选择仅本次使用")?;
        }
        let data = Settings {
            config: self.config.clone(),
            auth: self.auth,
            endpoint,
            #[cfg(not(target_os = "macos"))]
            key: if self.auth == Auth::Saved {
                self.key.clone()
            } else {
                None
            },
        };
        serde_json::to_writer_pretty(&mut file, &data)?;
        file.flush()?;
        file.as_file().sync_all()?;
        file.persist(dir.join("model.json"))?;
        File::open(dir)?.sync_all()?;
        Ok(())
    }

    pub fn load(home: &Path) -> Result<Option<Self>> {
        let dir = directory(home)?;
        let path = dir.join("model.json");
        let file = match OpenOptions::new()
            .read(true)
            .custom_flags(
                (rustix::fs::OFlags::NOFOLLOW | rustix::fs::OFlags::NONBLOCK).bits() as i32,
            )
            .open(path)
        {
            Ok(file) => file,
            Err(e) if e.kind() == std::io::ErrorKind::NotFound => return Ok(None),
            Err(_) => bail!("无法读取模型配置"),
        };
        let meta = file.metadata()?;
        ensure!(
            meta.is_file() && meta.permissions().mode() & 0o077 == 0 && meta.len() < 65536,
            "模型配置必须是 0600 的普通文件"
        );
        let data: Settings = serde_json::from_reader(file.take(65536))
            .map_err(|_| anyhow::anyhow!("模型配置损坏，请重新设置"))?;
        ensure!(
            data.config.endpoint()?.as_str() == data.endpoint,
            "服务地址已改变，请重新设置密钥"
        );
        ensure!(data.auth != Auth::Session, "请重新设置当前会话");
        #[cfg(target_os = "macos")]
        let key = if data.auth == Auth::Saved {
            use security_framework::passwords::{PasswordOptions, generic_password};
            let bytes = generic_password(PasswordOptions::new_generic_password(
                SERVICE,
                &account(&dir, &data.endpoint),
            ))
            .context("无法读取 macOS 钥匙串，请重新设置")?;
            Some(String::from_utf8(bytes).context("钥匙串中的密钥格式错误")?)
        } else {
            None
        };
        #[cfg(not(target_os = "macos"))]
        let key = data.key;
        Self::new(data.config, data.auth, key).map(Some)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::os::unix::fs::symlink;

    fn config() -> Config {
        Config {
            base_url: "http://127.0.0.1:1234/v1".into(),
            model: "local".into(),
            structured: false,
            request_timeout: 30,
            reasoning_effort: None,
            max_output_tokens: None,
        }
    }

    #[test]
    fn managed_login_remembers_only_a_provider_and_cannot_be_redirected() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path();
        let selected = Profile::chatgpt("model-name".into())?;
        selected.save(home)?;
        let saved = Profile::load(home)?.unwrap();
        assert!(saved.auth() == Auth::ChatGpt && saved.key.is_none());
        assert_eq!(saved.config().model, "model-name");
        assert!(saved.with_model(config()).is_err());
        assert!(Profile::new(config(), Auth::ChatGpt, None).is_err());
        assert!(Profile::new(saved.config().clone(), Auth::Saved, Some("unused".into())).is_err());
        assert!(Chat::new(saved.config().clone(), Some("unused".into())).is_err());
        Profile::forget_chatgpt(home)?;
        assert!(Profile::load(home)?.is_none());
        Profile::new(config(), Auth::None, None)?.save(home)?;
        Profile::forget_chatgpt(home)?;
        assert_eq!(Profile::load(home)?.unwrap().config(), &config());
        Ok(())
    }

    #[test]
    fn chatgpt_effort_is_optional_scoped_and_persistent() -> Result<()> {
        let dir = tempfile::tempdir()?;
        let home = dir.path();
        let model = codex::ModelOption {
            id: "account-model".into(),
            efforts: vec![codex::ReasoningEffort::try_from("max".to_owned()).unwrap()],
            default_effort: None,
        };
        let path = home.join("settings/model.json");
        Profile::chatgpt(model.id.clone())?.save(home)?;
        let old = fs::read(&path)?;
        assert!(!String::from_utf8_lossy(&old).contains("reasoning_effort"));
        assert!(
            Profile::load(home)?
                .unwrap()
                .config()
                .reasoning_effort
                .is_none()
        );
        assert!(Profile::chatgpt_choice(&model, Some("high")).is_err());
        Profile::chatgpt_choice(&model, Some("max"))?.save(home)?;
        let saved = Profile::load(home)?.unwrap();
        assert_eq!(
            saved.config().reasoning_effort.as_ref().unwrap().as_str(),
            "max"
        );
        let mut api = config();
        api.reasoning_effort = saved.config().reasoning_effort.clone();
        assert!(api.endpoint().is_err());
        Profile::chatgpt_choice(&model, None)?.save(home)?;
        assert_eq!(fs::read(&path)?, old);
        Ok(())
    }

    #[cfg(target_os = "macos")]
    #[test]
    #[ignore = "writes and removes an isolated synthetic macOS keychain item"]
    fn keychain_round_trip_leaves_no_secret_in_settings() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path();
        let dir = directory(home)?;
        let profile = Profile::new(config(), Auth::Saved, Some("synthetic-flash-canary".into()))?;
        let account = account(&dir, profile.config().endpoint()?.as_str());
        profile.save(home)?;
        let result = Profile::load(home);
        security_framework::passwords::delete_generic_password(SERVICE, &account)?;
        let restored = result?.context("profile missing")?;
        assert!(restored.key == profile.key);
        assert!(!fs::read_to_string(dir.join("model.json"))?.contains("synthetic-flash-canary"));
        Ok(())
    }

    #[test]
    fn profile_round_trip_and_session_only_keys() -> Result<()> {
        let root = tempfile::tempdir()?;
        let home = root.path();
        assert!(Profile::load(home)?.is_none());
        let profile = Profile::new(config(), Auth::None, None)?;
        profile.save(home)?;
        let path = home.join("settings/model.json");
        let before = fs::read(&path)?;
        assert_eq!(fs::metadata(&path)?.permissions().mode() & 0o777, 0o600);
        assert_eq!(Profile::load(home)?.unwrap().config(), &config());
        let session = Profile::new(config(), Auth::Session, Some("private".into()))?;
        session.save(home)?;
        assert_eq!(fs::read(&path)?, before);
        let mut other = config();
        other.base_url = OPENAI.into();
        assert!(session.with_model(other.clone()).is_err());
        assert!(Profile::new(other, Auth::None, None).is_err());
        fs::set_permissions(&path, fs::Permissions::from_mode(0o644))?;
        assert!(Profile::load(home).is_err());
        fs::remove_file(&path)?;
        symlink("/dev/null", &path)?;
        assert!(Profile::load(home).is_err());
        Ok(())
    }

    #[test]
    fn endpoint_must_match_and_failures_never_echo_config_data() -> Result<()> {
        let root = tempfile::tempdir()?;
        Profile::new(config(), Auth::None, None)?.save(root.path())?;
        let path = root.path().join("settings/model.json");
        let mut data: Settings = serde_json::from_slice(&fs::read(&path)?)?;
        data.config.base_url = DEEPSEEK.to_owned();
        fs::write(&path, serde_json::to_vec(&data)?)?;
        assert!(Profile::load(root.path()).is_err());
        fs::write(&path, r#"{"auth":"unprintable_secret"}"#)?;
        let err = Profile::load(root.path()).err().unwrap();
        assert!(!format!("{err:#}").contains("unprintable_secret"));
        Ok(())
    }
}
