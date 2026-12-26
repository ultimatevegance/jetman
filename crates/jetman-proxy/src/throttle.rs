use serde::{Deserialize, Serialize};
use std::time::Duration;

/// Built-in Network Conditioning presets modeled after Proxyman / Charles / Apple Network Link Conditioner.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum NetworkProfile {
    #[default]
    Off,
    Wifi,
    Lte4g,
    Fast3g,
    Slow3g,
    Edge2g,
    Lossy3g,
}

impl NetworkProfile {
    pub const ALL: [Self; 7] = [
        Self::Off,
        Self::Wifi,
        Self::Lte4g,
        Self::Fast3g,
        Self::Slow3g,
        Self::Edge2g,
        Self::Lossy3g,
    ];

    pub fn label(self) -> &'static str {
        match self {
            Self::Off => "No Throttling (Full Speed)",
            Self::Wifi => "Wi-Fi (30 Mbps · 10ms)",
            Self::Lte4g => "4G LTE (12 Mbps · 50ms)",
            Self::Fast3g => "Fast 3G (1.6 Mbps · 150ms)",
            Self::Slow3g => "Slow 3G (400 Kbps · 400ms)",
            Self::Edge2g => "Edge 2G (240 Kbps · 800ms)",
            Self::Lossy3g => "Very Bad Network (300 Kbps · 600ms · 10% Drop)",
        }
    }

    pub fn short_label(self) -> &'static str {
        match self {
            Self::Off => "Full Speed",
            Self::Wifi => "Wi-Fi",
            Self::Lte4g => "4G LTE",
            Self::Fast3g => "Fast 3G",
            Self::Slow3g => "Slow 3G",
            Self::Edge2g => "Edge 2G",
            Self::Lossy3g => "Lossy 10%",
        }
    }

    pub fn next(self) -> Self {
        match self {
            Self::Off => Self::Lte4g,
            Self::Wifi => Self::Lte4g,
            Self::Lte4g => Self::Fast3g,
            Self::Fast3g => Self::Slow3g,
            Self::Slow3g => Self::Edge2g,
            Self::Edge2g => Self::Lossy3g,
            Self::Lossy3g => Self::Off,
        }
    }

    pub fn config(self) -> ThrottleConfig {
        match self {
            Self::Off => ThrottleConfig::default(),
            Self::Wifi => ThrottleConfig {
                profile: self,
                latency_ms: 10,
                download_kbps: 3_750,
                upload_kbps: 1_500,
                drop_rate_pct: 0,
            },
            Self::Lte4g => ThrottleConfig {
                profile: self,
                latency_ms: 50,
                download_kbps: 1_500,
                upload_kbps: 600,
                drop_rate_pct: 0,
            },
            Self::Fast3g => ThrottleConfig {
                profile: self,
                latency_ms: 150,
                download_kbps: 200,
                upload_kbps: 95,
                drop_rate_pct: 0,
            },
            Self::Slow3g => ThrottleConfig {
                profile: self,
                latency_ms: 400,
                download_kbps: 50,
                upload_kbps: 25,
                drop_rate_pct: 0,
            },
            Self::Edge2g => ThrottleConfig {
                profile: self,
                latency_ms: 800,
                download_kbps: 30,
                upload_kbps: 15,
                drop_rate_pct: 0,
            },
            Self::Lossy3g => ThrottleConfig {
                profile: self,
                latency_ms: 600,
                download_kbps: 38,
                upload_kbps: 18,
                drop_rate_pct: 10,
            },
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ThrottleConfig {
    pub profile: NetworkProfile,
    /// Added one-way/RTT simulated latency in milliseconds.
    pub latency_ms: u64,
    /// Download cap in KB/s (`0` = unlimited).
    pub download_kbps: u64,
    /// Upload cap in KB/s (`0` = unlimited).
    pub upload_kbps: u64,
    /// Simulated request drop percentage (`0..=100`).
    pub drop_rate_pct: u8,
}

impl Default for ThrottleConfig {
    fn default() -> Self {
        Self {
            profile: NetworkProfile::Off,
            latency_ms: 0,
            download_kbps: 0,
            upload_kbps: 0,
            drop_rate_pct: 0,
        }
    }
}

impl ThrottleConfig {
    pub fn is_active(&self) -> bool {
        self.profile != NetworkProfile::Off
            && (self.latency_ms > 0
                || self.download_kbps > 0
                || self.upload_kbps > 0
                || self.drop_rate_pct > 0)
    }

    /// Computes realistic pacing delay for transferring `bytes` at `kbps` KB/s (capped at 30s per chunk).
    pub fn transfer_delay(bytes: usize, kbps: u64) -> Duration {
        if bytes == 0 || kbps == 0 {
            return Duration::ZERO;
        }
        let bytes_per_sec = (kbps as f64) * 1024.0;
        let secs = ((bytes as f64) / bytes_per_sec).min(30.0);
        Duration::from_secs_f64(secs)
    }

    /// Deterministically decides whether request `seq` should experience simulated packet drop.
    pub fn should_drop(&self, seq: u64) -> bool {
        if self.drop_rate_pct == 0 || !self.is_active() {
            return false;
        }
        if self.drop_rate_pct >= 100 {
            return true;
        }
        // SplitMix64 mixing so drops distribute evenly across sequential IDs without external RNG
        let mut z = seq.wrapping_add(0x9e37_79b9_7f4a_7c15);
        z = (z ^ (z >> 30)).wrapping_mul(0xbf58_476d_1ce4_e5b9);
        z = (z ^ (z >> 27)).wrapping_mul(0x94d0_49bb_1331_11eb);
        z ^= z >> 31;
        (z % 100) < u64::from(self.drop_rate_pct)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn computes_bandwidth_pacing_and_drop_distribution() {
        let slow3g = NetworkProfile::Slow3g.config();
        assert!(slow3g.is_active());
        assert_eq!(slow3g.latency_ms, 400);
        // 50 KB at 50 KB/s => ~1000 ms
        let d = ThrottleConfig::transfer_delay(50 * 1024, slow3g.download_kbps);
        assert!((d.as_millis() as i64 - 1000).abs() <= 5);

        let lossy = NetworkProfile::Lossy3g.config();
        let drops = (1..=1000).filter(|&i| lossy.should_drop(i)).count();
        assert!(
            (60..=140).contains(&drops),
            "expected ~10% drops, got {drops}"
        );
    }
}
