use crate::instances::tuner::RampEnd;
use crate::model::{CrashKind, DiscordEvents};

#[derive(Clone, Debug, PartialEq)]
pub enum Event {
    Crash { name: String, place_id: Option<i64>, game: Option<String> },
    Hang { name: String },
    Disconnect { name: String, reason: Option<String> },
    Launch { name: String, place_id: Option<i64>, game: Option<String> },
    SignIn { name: String, note: String },
    Throttled { name: String },
    Update { version: String },
    PcMemory { pct: u32, clients: usize },
    PcGpu { pct: u32, clients: usize },
    Restart { name: String, cause: CrashKind },
    Breaker { name: String, count: u32, window_min: u32 },
    GaveUp { name: String, reason: String },
    BatchDone { total: usize, in_game: usize, done: usize, failed: usize },
    Status { in_game: usize, disconnected: usize, given_up: usize, ram_mb: f64, cpu_pct: Option<f64> },
    AfkBlocked,
    Woke { slept_min: u32, clients: usize, relaunching: usize },
    Outage { clients: usize },
    Recovered { minutes: u64 },
    Report { lines: Vec<String>, needs_you: bool },
    FleetUpdated { version: Option<String>, started: usize, total: usize },
    MultiBroken { version: String },
    VaultFailures { count: u32 },
    MainChoppy { name: String, low: u32, usual: u32, cause: Choppy },
    TunerDone { n: u8, end: RampEnd },
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Choppy {
    Alts,
    NotAlts,
}

impl Event {
    pub(crate) fn wanted(&self, v: &DiscordEvents) -> bool {
        match self {
            Self::Crash { .. } | Self::MultiBroken { .. } => v.crash,
            Self::Hang { .. } => v.hang,
            Self::Disconnect { .. }
            | Self::AfkBlocked
            | Self::Woke { .. }
            | Self::Outage { .. }
            | Self::Recovered { .. } => v.disconnect,
            Self::Launch { .. } => v.launch,
            Self::SignIn { .. } => v.sign_in,
            Self::Throttled { .. } => v.throttle,
            Self::Update { .. } => v.update,
            Self::PcMemory { .. } | Self::PcGpu { .. } => v.pc,
            Self::Restart { cause: CrashKind::Mem, .. } => v.mem_restart,
            Self::Restart { .. } | Self::FleetUpdated { .. } => v.restart,
            Self::Breaker { .. } | Self::GaveUp { .. } => v.breaker,
            Self::BatchDone { .. } => v.batch_done,
            Self::Status { .. } => v.status_every_min > 0,
            Self::Report { .. } => !v.report_at.is_empty(),
            Self::VaultFailures { .. } => v.vault,
            Self::MainChoppy { .. } | Self::TunerDone { .. } => v.tuner,
        }
    }

    pub(crate) fn severity(&self) -> u8 {
        match self {
            Self::Crash { .. }
            | Self::Breaker { .. }
            | Self::GaveUp { .. }
            | Self::AfkBlocked
            | Self::Outage { .. }
            | Self::MultiBroken { .. }
            | Self::VaultFailures { .. } => 2,
            Self::Hang { .. }
            | Self::Disconnect { .. }
            | Self::SignIn { .. }
            | Self::PcMemory { .. }
            | Self::PcGpu { .. }
            | Self::Woke { .. }
            | Self::MainChoppy { .. } => 1,
            Self::BatchDone { failed, .. } if *failed > 0 => 1,
            Self::Report { needs_you: true, .. } => 1,
            Self::FleetUpdated { version: None, .. } => 1,
            Self::FleetUpdated { started, total, .. } if started < total => 1,
            _ => 0,
        }
    }

    pub(crate) fn line(&self) -> String {
        match self {
            Self::Crash { name, game: Some(g), .. } => {
                format!("💥 {}", tr!("**{name}**: the client crashed in {game}.", name = name, game = g))
            }
            Self::Crash { name, place_id: Some(p), .. } => {
                format!("💥 {}", tr!("**{name}**: the client crashed (place {place}).", name = name, place = p))
            }
            Self::Crash { name, .. } => format!("💥 {}", tr!("**{name}**: the client crashed.", name = name)),
            Self::Hang { name } => format!("🧊 {}", tr!("**{name}**: the client stopped responding.", name = name)),
            Self::Disconnect { name, reason: Some(r) } => {
                format!("🔌 {}", tr!("**{name}**: disconnected by Roblox ({reason}).", name = name, reason = r))
            }
            Self::Disconnect { name, reason: None } => {
                format!("🔌 {}", tr!("**{name}**: disconnected by Roblox.", name = name))
            }
            Self::Launch { name, game: Some(g), .. } => {
                format!("🎮 {}", tr!("**{name}**: in {game}.", name = name, game = g))
            }
            Self::Launch { name, place_id: Some(p), .. } => {
                format!("🎮 {}", tr!("**{name}**: in game (place {place}).", name = name, place = p))
            }
            Self::Launch { name, .. } => format!("🎮 {}", tr!("**{name}**: in game.", name = name)),
            Self::SignIn { name, note } => format!("🔐 **{name}**: {note}."),
            Self::Throttled { name } => {
                format!("🐢 {}", tr!("**{name}**: slowed down, it uses too much memory.", name = name))
            }
            Self::Update { version } => format!("⬆️ {}", tr!("RoALT {version} is out.", version = version)),
            Self::PcMemory { pct, clients } => {
                format!("🧠 {}", tr!("This PC's memory is {pct}% full (clients running: {n}).", pct = pct, n = clients))
            }
            Self::PcGpu { pct, clients } => format!(
                "🖥️ {}",
                tr!("The clients keep the GPU at {pct}% (clients running: {n}).", pct = pct, n = clients)
            ),
            Self::Restart { name, cause: CrashKind::Disconnect } => {
                format!("🔁 {}", tr!("**{name}**: rejoined.", name = name))
            }
            Self::Restart { name, cause: CrashKind::Mem } => {
                format!("🧹 {}", tr!("**{name}**: restarted, it used too much memory.", name = name))
            }
            Self::Restart { name, cause: CrashKind::Timed } => {
                format!("⏱️ {}", tr!("**{name}**: restarted on its timer.", name = name))
            }
            Self::Restart { name, cause: CrashKind::Hang } => {
                format!("🔁 {}", tr!("**{name}**: restarted after it stopped responding.", name = name))
            }
            Self::Restart { name, cause: CrashKind::Crash } => {
                format!("🔁 {}", tr!("**{name}**: restarted after a crash.", name = name))
            }
            Self::Breaker { name, count, window_min } => format!(
                "⛔ {}",
                trn!(
                    *count,
                    "**{name}**: RoALT gave up after {n} relaunch in {minutes} min.",
                    "**{name}**: RoALT gave up after {n} relaunches in {minutes} min.",
                    name = name,
                    minutes = window_min
                )
            ),
            Self::GaveUp { name, reason } => {
                let why = reason.trim().trim_end_matches('.');
                format!("⛔ **{name}**: {why}.")
            }
            Self::AfkBlocked => format!(
                "🔒 {}",
                tr!(
                    "Windows is locked, so anti-AFK can't press keys: clients in a game will be disconnected for idling after 20 minutes. Unlock the PC to keep them in."
                )
            ),
            Self::Woke { slept_min, clients, relaunching } => format!(
                "💤 {}",
                trn!(
                    *clients,
                    "The PC slept for {minutes} min. {relaunching} of {n} client is being relaunched.",
                    "The PC slept for {minutes} min. {relaunching} of {n} clients are being relaunched.",
                    minutes = slept_min,
                    relaunching = relaunching
                )
            ),
            Self::Outage { clients } => format!(
                "🌐 {}",
                tr!(
                    "Roblox or the connection seems to be down (clients dropped at once: {n}). RoALT waits and brings them back.",
                    n = clients
                )
            ),
            Self::Recovered { minutes } => {
                format!("✅ {}", tr!("Back after {minutes} min: clients are coming back.", minutes = minutes))
            }
            Self::FleetUpdated { version: Some(version), started, total } => format!(
                "⬆️ {}",
                tr!(
                    "Roblox updated to {version}. Clients started again: {started} of {total}.",
                    version = version,
                    started = started,
                    total = total
                )
            ),
            Self::FleetUpdated { version: None, started, total } => format!(
                "⚠️ {}",
                tr!(
                    "Roblox couldn't be updated. Clients started again: {started} of {total}.",
                    started = started,
                    total = total
                )
            ),
            Self::MultiBroken { version } => format!(
                "⚠️ {}",
                tr!(
                    "Roblox {version} closed a client when another one started: multi-instance may not work on this build.",
                    version = version
                )
            ),
            Self::VaultFailures { count } => format!("🔐 {}", vault_failures(*count)),
            Self::MainChoppy { name, low, usual, cause: Choppy::Alts } => format!(
                "📉 {}",
                tr!(
                    "**{name}** (MAIN) runs choppy: 1% low {fps} FPS, usually {usual}. The alts are already held back as far as they go.",
                    name = name,
                    fps = low,
                    usual = usual
                )
            ),
            Self::MainChoppy { name, low, usual, cause: Choppy::NotAlts } => format!(
                "📉 {}",
                tr!(
                    "**{name}** (MAIN) runs choppy: 1% low {fps} FPS, usually {usual}. Holding the alts back didn't help, so the game or this PC is the cause.",
                    name = name,
                    fps = low,
                    usual = usual
                )
            ),
            Self::TunerDone { n, end } => format!("🧪 {}", tuner_done(*n, *end)),
            Self::Report { lines, .. } => lines.join(
                "
",
            ),
            Self::BatchDone { total, in_game, done, failed } => {
                let mut s = format!(
                    "🚀 {}",
                    tr!("Batch finished: {in_game} of {total} in game", in_game = in_game, total = total)
                );
                if *done > 0 {
                    s += &tr!(", {done} done", done = done);
                }
                if *failed > 0 {
                    s += &tr!(", {failed} failed", failed = failed);
                }
                s + "."
            }
            Self::Status { in_game, disconnected, given_up, ram_mb, cpu_pct } => {
                if *in_game + *disconnected + *given_up == 0 {
                    return format!("📊 {}", tr!("0 clients running."));
                }
                let cpu = cpu_pct.map(|c| format!(" · {c:.0}% CPU")).unwrap_or_default();
                let ram = format!("{ram_mb:.0}");
                if *disconnected == 0 && *given_up == 0 {
                    format!(
                        "📊 {}",
                        trn!(
                            *in_game,
                            "{n} client running · {ram} MB RAM{cpu}.",
                            "{n} clients running · {ram} MB RAM{cpu}.",
                            ram = ram,
                            cpu = cpu
                        )
                    )
                } else {
                    let mut parts = vec![tr!("{n} in game", n = in_game)];
                    if *disconnected > 0 {
                        parts.push(tr!("{n} disconnected", n = disconnected));
                    }
                    if *given_up > 0 {
                        parts.push(tr!("{n} gave up", n = given_up));
                    }
                    format!("📊 {} · {ram} MB RAM{cpu}.", parts.join(", "))
                }
            }
        }
    }
}

fn tuner_done(n: u8, end: RampEnd) -> String {
    let after = match end {
        RampEnd::Smooth => tr!("One more made MAIN choppy."),
        RampEnd::Ram => tr!("One more would fill this PC's memory."),
        RampEnd::Cpu => tr!("One more would max out the CPU."),
        RampEnd::Gpu => tr!("One more would max out the graphics card."),
        RampEnd::AllFit => tr!("Every account it was given fit."),
        _ => return tr!("Find my limit stopped early. Alts that ran with MAIN smooth: {n}.", n = n),
    };
    format!("{} {after}", tr!("Find my limit is done. Alts that ran with MAIN smooth: {n}.", n = n))
}

pub(crate) fn vault_failures(count: u32) -> String {
    tr!("Wrong master password or recovery code tries before this unlock: {n}.", n = count)
}
