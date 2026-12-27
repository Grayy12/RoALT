use serde::{Deserialize, Serialize};
use ts_rs::TS;

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct MemThrottle {
    pub mb: u32,
    pub cpu_cap: u8,
}

impl Default for MemThrottle {
    fn default() -> Self {
        Self { mb: 0, cpu_cap: 10 }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TunerMode {
    Off,
    #[default]
    Watch,
    Auto,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TunerAim {
    Strict,
    #[default]
    Balanced,
    Relaxed,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct TunerSettings {
    pub mode: TunerMode,
    pub aim: TunerAim,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Gpu {
    #[default]
    Auto,
    PowerSaving,
    HighPerformance,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GpuAdapter {
    pub name: String,
    pub kind: Gpu,
    #[serde(skip)]
    #[ts(skip)]
    pub luid: u64,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum Msaa {
    Default,
    #[default]
    X1,
    X2,
    X4,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum TextureQuality {
    Default,
    #[default]
    Lowest,
    Low,
    Medium,
    High,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum RenderMode {
    #[default]
    Default,
    D3d11,
    Vulkan,
    Opengl,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct RenderFlags {
    pub msaa: Msaa,
    pub texture: TextureQuality,
    pub mode: RenderMode,
    pub gray_sky: bool,
    pub no_grass: bool,
    pub lowest_frm: bool,
    pub pause_voxelizer: bool,
}

impl Default for RenderFlags {
    fn default() -> Self {
        Self {
            msaa: Msaa::X1,
            texture: TextureQuality::Lowest,
            mode: RenderMode::Default,
            gray_sky: false,
            no_grass: true,
            lowest_frm: true,
            pause_voxelizer: false,
        }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FlagScope {
    #[default]
    Global,
    Account,
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Adaptive {
    pub enabled: bool,
    pub background: Limits,
}

impl Default for Adaptive {
    fn default() -> Self {
        Self { enabled: false, background: Limits { cpu_cap: Some(25), eco: true, ..Limits::default() } }
    }
}

#[derive(Serialize, Deserialize, TS, Clone, Copy, Debug, Default, PartialEq, Eq)]
#[serde(rename_all = "camelCase", default)]
#[ts(export)]
pub struct Limits {
    pub cpu_cap: Option<u8>,
    pub eco: bool,
    pub trim_every_min: Option<u32>,
    #[ts(type = "number | null")]
    pub affinity: Option<u64>,
    #[serde(skip_serializing_if = "std::ops::Not::not")]
    #[ts(as = "Option<bool>", optional)]
    pub boost: bool,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct SystemUsage {
    pub cpu_pct: Option<f64>,
    pub mem_used_mb: f64,
    pub mem_total_mb: f64,
}

#[derive(Serialize, Deserialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct GameRule {
    pub universe_id: i64,
    pub name: String,
    pub profile: crate::performance::Profile,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct OwnUsage {
    pub cpu_pct: Option<f64>,
    pub memory_mb: f64,
    pub private_mb: f64,
    pub processes: u32,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct ClientMetrics {
    pub instance_id: String,
    pub pid: u32,
    pub cpu_pct: Option<f64>,
    pub memory_mb: f64,
    pub private_mb: f64,
    pub read_bps: Option<f64>,
    pub write_bps: Option<f64>,
    pub gpu_pct: Option<f64>,
    pub gpu_mem_mb: Option<f64>,
    pub fps: Option<f64>,
    pub fps_low: Option<f64>,
    pub frame_why: Option<crate::instances::tuner::FrameWhy>,
}

#[derive(Serialize, TS, Clone, Copy, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub enum FrameTiming {
    Idle,
    On,
    NeedsAccess,
    SignOut,
    Failed,
}

#[derive(Serialize, TS, Clone, Debug, PartialEq)]
#[serde(rename_all = "camelCase")]
#[ts(export)]
pub struct BandwidthStatus {
    pub kbps: u32,
    pub active: bool,
}
