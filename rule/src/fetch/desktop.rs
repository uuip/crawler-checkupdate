use crate::client::CLIENT;
use crate::parser::appcast::parse_chatgpt_appcast;
use anyhow::{Context, Result, ensure};
use reqwest::header::USER_AGENT;
use reqwest::{RequestBuilder, Url};
use serde_json::Value;
use std::path::PathBuf;
use std::process::Command;
use std::{env, fs};

pub(super) fn antigravity_request(url: Url) -> Result<RequestBuilder> {
    ensure!(
        url.scheme() == "https"
            && url.host_str()
                == Some("antigravity-hub-auto-updater-974169037036.us-central1.run.app"),
        "Antigravity 更新地址无效"
    );
    let version = app_version("Antigravity", "CFBundleShortVersionString")?;
    let staging_id = fs::read_to_string(app_support()?.join("Antigravity/.updaterId"))
        .context("无法读取 Antigravity 的更新分组 ID")?;
    Ok(CLIENT
        .get(url)
        .header(USER_AGENT, "electron-builder")
        .header("x-app-version", version)
        .header("x-user-staging-id", staging_id.trim()))
}

pub(super) async fn check_chatgpt(feed: &str) -> Result<String> {
    let mut url = Url::parse(feed).context("ChatGPT 更新地址无效")?;
    ensure!(
        url.scheme() == "https"
            && url.host_str() == Some("updates.oaistatic.com")
            && url.path() == "/codex/app/appcast",
        "ChatGPT 更新地址无效"
    );

    let state = fs::read_to_string(
        app_support()?.join("com.openai.codex/production-appcast-bootstrap.json"),
    )
    .context("无法读取 ChatGPT 的更新配置")?;
    let state: Value = serde_json::from_str(&state)?;
    ensure!(
        state["backendAppcastEnabled"].as_bool() == Some(true),
        "ChatGPT 未启用此更新接口"
    );
    let installation_id = state["installationId"]
        .as_str()
        .filter(|id| !id.is_empty())
        .context("缺少 ChatGPT 更新安装 ID")?;
    let version = app_version("ChatGPT", "CFBundleShortVersionString")?;
    let sparkle_version = plist_value(
        "/Applications/ChatGPT.app/Contents/Frameworks/Sparkle.framework/Versions/Current/Resources/Info.plist",
        "CFBundleShortVersionString",
    )
    .context("无法读取 ChatGPT 的 Sparkle 版本")?;
    let build = app_version("ChatGPT", "CFBundleVersion")?.parse()?;
    let os_version = command_output(Command::new("/usr/bin/sw_vers").arg("-productVersion"))?;
    let arch = match env::consts::ARCH {
        "aarch64" => "arm64",
        "x86_64" => "x64",
        _ => anyhow::bail!("ChatGPT 更新接口不支持当前架构"),
    };
    url.query_pairs_mut()
        .append_pair("installation_id", installation_id)
        .append_pair("arch", arch)
        .append_pair("app_version", &version)
        .append_pair("os-version", &os_version);

    let text = CLIENT
        .get(url)
        .header(
            USER_AGENT,
            format!("ChatGPT/{version} Sparkle/{sparkle_version}"),
        )
        .send()
        .await
        .and_then(reqwest::Response::error_for_status)
        .map_err(reqwest::Error::without_url)?
        .text()
        .await
        .map_err(reqwest::Error::without_url)?;
    Ok(parse_chatgpt_appcast(&text, build, arch, &os_version)?.unwrap_or(version))
}

fn app_support() -> Result<PathBuf> {
    let home = env::var_os("HOME").context("缺少 HOME")?;
    Ok(PathBuf::from(home).join("Library/Application Support"))
}

fn app_version(app: &str, key: &str) -> Result<String> {
    plist_value(&format!("/Applications/{app}.app/Contents/Info.plist"), key)
        .with_context(|| format!("无法读取 {app} 的 {key}"))
}

fn plist_value(path: &str, key: &str) -> Result<String> {
    command_output(Command::new("/usr/bin/plutil").args(["-extract", key, "raw", "-o", "-", path]))
}

fn command_output(command: &mut Command) -> Result<String> {
    let output = command.output()?;
    ensure!(
        output.status.success(),
        "{:?} 执行失败",
        command.get_program()
    );
    Ok(String::from_utf8(output.stdout)?.trim().to_owned())
}
