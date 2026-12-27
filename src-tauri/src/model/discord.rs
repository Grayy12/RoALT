use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct DiscordRpc {
    pub show_game: bool,
    pub show_count: bool,
    pub show_elapsed: bool,
    pub show_buttons: bool,
    pub custom_details: String,
    pub custom_state: String,
    pub activity: RpcActivity,
    pub status_text: RpcStatusText,
    pub image: RpcImage,
    pub image_url: String,
    pub image_text: String,
    pub idle_details: String,
    pub idle_state: String,
    pub only_in_game: bool,
    pub button1_label: String,
    pub button1_url: String,
    pub button2_label: String,
    pub button2_url: String,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum RpcActivity {
    #[default]
    Playing,
    Watching,
    Listening,
    Competing,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum RpcStatusText {
    #[default]
    App,
    Details,
    State,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq, Default)]
#[serde(rename_all = "lowercase")]
#[ts(export)]
pub enum RpcImage {
    #[default]
    Logo,
    Game,
    Custom,
    None,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct RpcPreview {
    pub shown: bool,
    pub activity: RpcActivity,
    pub status_text: RpcStatusText,
    pub details: String,
    pub state: Option<String>,
    pub image: Option<String>,
    pub image_text: String,
    pub elapsed: bool,
    pub buttons: Vec<String>,
}

impl Default for DiscordRpc {
    fn default() -> Self {
        Self {
            show_game: true,
            show_count: true,
            show_elapsed: true,
            show_buttons: true,
            custom_details: String::new(),
            custom_state: String::new(),
            activity: RpcActivity::Playing,
            status_text: RpcStatusText::App,
            image: RpcImage::Logo,
            image_url: String::new(),
            image_text: String::new(),
            idle_details: String::new(),
            idle_state: String::new(),
            only_in_game: false,
            button1_label: String::new(),
            button1_url: String::new(),
            button2_label: String::new(),
            button2_url: String::new(),
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum PingLevel {
    #[default]
    Urgent,
    Warnings,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct DiscordEvents {
    pub crash: bool,
    pub hang: bool,
    pub mem_restart: bool,
    pub disconnect: bool,
    pub restart: bool,
    pub breaker: bool,
    pub batch_done: bool,
    pub launch: bool,
    pub sign_in: bool,
    pub throttle: bool,
    pub update: bool,
    pub pc: bool,
    pub status_every_min: u32,
    pub ping: String,
    pub ping_level: PingLevel,
    pub report_at: String,
    pub vault: bool,
    pub tuner: bool,
}

impl Default for DiscordEvents {
    fn default() -> Self {
        Self {
            crash: true,
            hang: true,
            mem_restart: true,
            disconnect: true,
            restart: true,
            breaker: true,
            batch_done: true,
            launch: false,
            sign_in: true,
            throttle: false,
            update: true,
            pc: false,
            status_every_min: 0,
            ping: String::new(),
            ping_level: PingLevel::default(),
            report_at: String::new(),
            vault: false,
            tuner: false,
        }
    }
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct DiscordStatus {
    pub configured: bool,
    pub webhook: Option<String>,
}
