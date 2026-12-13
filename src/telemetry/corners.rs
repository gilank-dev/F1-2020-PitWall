//! Verified telemetry corner detector & per-track corner-by-corner guidance learner (Zero Fake Data).

use serde::{Deserialize, Serialize};
use std::fs;
use std::path::PathBuf;

use crate::config::data_dir;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct CornerNode {
    pub id: u8,
    pub label: String,         // e.g. "T1"
    pub direction: String,     // "Left" | "Right"
    pub sector: u8,            // 1..=3
    pub entry_dist_m: f32,     // start of corner / brake zone
    pub apex_dist_m: f32,      // peak curvature / minimum speed point
    pub exit_dist_m: f32,
    pub apex_world_x: f32,
    pub apex_world_z: f32,
    pub brake_start_m: Option<f32>,  // learned from real telemetry braking input
    pub target_gear: Option<i8>,     // learned from real telemetry min gear
    pub ref_apex_kmh: Option<u16>,   // best recorded clean apex speed
    pub last_apex_kmh: Option<u16>,  // player's last pass apex speed
    pub best_time_ms: Option<u32>,
    pub last_time_ms: Option<u32>,
    pub delta_ms: Option<i32>,       // last - best (+ = slower, - = faster)
    pub voice_enabled: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct NextCornerCue {
    pub id: u8,
    pub label: String,
    pub direction: String,
    pub distance_m: f32,
    pub brake_in_m: Option<f32>,
    pub target_gear: Option<i8>,
    pub ref_apex_kmh: Option<u16>,
    pub last_delta_ms: Option<i32>,
    pub hint: String,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedCornerCache {
    track_id: i8,
    track_length_m: u16,
    corners: Vec<CornerNode>,
}

#[derive(Debug, Default)]
struct ActivePass {
    start_dist: f32,
    start_time_s: f32,
    brake_start: Option<f32>,
    min_kmh: u16,
    min_dist: f32,
    min_world_x: f32,
    min_world_z: f32,
    min_gear: i8,
    steer_weighted_sum: f32,
    steer_samples: u32,
    sector: u8,
}

#[derive(Debug)]
pub struct CornerLearner {
    track_id: i8,
    track_length_m: u16,
    pub corners: Vec<CornerNode>,
    active: Option<ActivePass>,
    last_announced_id: Option<u8>,
    last_announce_time: f64,
}

impl CornerLearner {
    pub fn new() -> Self {
        Self {
            track_id: -1,
            track_length_m: 0,
            corners: Vec::new(),
            active: None,
            last_announced_id: None,
            last_announce_time: 0.0,
        }
    }

    pub fn set_track(&mut self, track_id: i8, track_length_m: u16) {
        if track_id == self.track_id && track_length_m == self.track_length_m {
            return;
        }
        self.track_id = track_id;
        self.track_length_m = track_length_m;
        self.active = None;
        self.last_announced_id = None;
        self.corners = self.load_cache().unwrap_or_default();
    }

    pub fn clear_cache(&mut self) {
        self.corners.clear();
        self.active = None;
        self.last_announced_id = None;
        if self.track_id >= 0 {
            let _ = fs::remove_file(Self::cache_path(self.track_id));
        }
    }

    pub fn set_corner_voice(&mut self, corner_id: u8, enabled: bool) -> bool {
        if let Some(c) = self.corners.iter_mut().find(|c| c.id == corner_id) {
            c.voice_enabled = enabled;
            self.save_cache();
            return true;
        }
        false
    }

    /// Seed initial Left/Right corner positions cleanly from verified 360-slot 2D circuit geometry if empty.
    pub fn seed_from_spline(&mut self, spline: &[[f32; 2]], s2_frac: f32, s3_frac: f32) {
        if self.track_length_m < 500 || spline.len() < 180 || !self.corners.is_empty() {
            return;
        }
        let n = spline.len();
        let mut curv = vec![0.0_f32; n];
        let step = 5usize; // ~50-90m chord captures true circuit turns and rejects noise
        for i in 0..n {
            let p0 = spline[(i + n - step) % n];
            let p1 = spline[i];
            let p2 = spline[(i + step) % n];
            let v1x = p1[0] - p0[0];
            let v1z = p1[1] - p0[1];
            let v2x = p2[0] - p1[0];
            let v2z = p2[1] - p1[1];
            let l1 = v1x.hypot(v1z).max(1e-3);
            let l2 = v2x.hypot(v2z).max(1e-3);
            let cross = (v1x * v2z - v1z * v2x) / (l1 * l2);
            curv[i] = cross;
        }

        // Collect local curvature peaks above threshold (~16 degrees bend over chord)
        let min_peak = 0.24_f32;
        let min_gap_slots = (n / 26).max(6);
        let mut peaks: Vec<(usize, f32)> = Vec::new();
        for i in 0..n {
            let abs_c = curv[i].abs();
            if abs_c < min_peak {
                continue;
            }
            let prev = curv[(i + n - 1) % n].abs();
            let next = curv[(i + 1) % n].abs();
            if abs_c >= prev && abs_c >= next {
                if let Some(&(last_i, last_c)) = peaks.last() {
                    if i.saturating_sub(last_i) < min_gap_slots {
                        if abs_c > last_c.abs() {
                            *peaks.last_mut().unwrap() = (i, curv[i]);
                        }
                        continue;
                    }
                }
                peaks.push((i, curv[i]));
            }
        }

        let len_m = self.track_length_m as f32;
        for (k, (slot_idx, signed_c)) in peaks.into_iter().enumerate() {
            let frac = slot_idx as f32 / n as f32;
            let apex_dist = (frac * len_m).clamp(0.0, len_m);
            let sector = if frac >= s3_frac { 3 } else if frac >= s2_frac { 2 } else { 1 };
            let entry_dist = (apex_dist - 55.0).max(0.0);
            let exit_dist = (apex_dist + 45.0).min(len_m);
            // Cross sign in XZ right-handed game space vs camera heading; refined once driver steers
            let dir = if signed_c < 0.0 { "Right" } else { "Left" };
            let num = (k + 1) as u8;
            self.corners.push(CornerNode {
                id: num,
                label: format!("T{num}"),
                direction: dir.into(),
                sector,
                entry_dist_m: (entry_dist * 10.0).round() / 10.0,
                apex_dist_m: (apex_dist * 10.0).round() / 10.0,
                exit_dist_m: (exit_dist * 10.0).round() / 10.0,
                apex_world_x: spline[slot_idx][0],
                apex_world_z: spline[slot_idx][1],
                brake_start_m: None,
                target_gear: None,
                ref_apex_kmh: None,
                last_apex_kmh: None,
                best_time_ms: None,
                last_time_ms: None,
                delta_ms: None,
                voice_enabled: true,
            });
        }
        if !self.corners.is_empty() {
            self.save_cache();
        }
    }

    /// Observe live player car telemetry to learn exact braking point, gear, steer direction, and corner delta.
    /// Returns `true` when `self.corners` changed.
    #[allow(clippy::too_many_arguments)]
    pub fn observe_player(
        &mut self,
        pit_status: u8,
        off_track: bool,
        lap_invalid: bool,
        lap_distance: f32,
        session_time_s: f32,
        speed_kmh: u16,
        throttle: f32,
        brake: f32,
        steer: f32,
        gear: i8,
        sector: u8,
        world_x: f32,
        world_z: f32,
    ) -> bool {
        if self.track_length_m < 500 || pit_status != 0 || off_track || lap_distance < 0.0 {
            self.active = None;
            return false;
        }
        let len_m = self.track_length_m as f32;
        if lap_distance > len_m {
            return false;
        }

        let in_corner_zone = brake >= 0.28 || steer.abs() >= 0.24;
        match &mut self.active {
            None => {
                if in_corner_zone && speed_kmh >= 55 {
                    self.active = Some(ActivePass {
                        start_dist: lap_distance,
                        start_time_s: session_time_s,
                        brake_start: if brake >= 0.30 { Some(lap_distance) } else { None },
                        min_kmh: speed_kmh,
                        min_dist: lap_distance,
                        min_world_x: world_x,
                        min_world_z: world_z,
                        min_gear: gear.max(1),
                        steer_weighted_sum: if steer.abs() >= 0.12 { steer } else { 0.0 },
                        steer_samples: if steer.abs() >= 0.12 { 1 } else { 0 },
                        sector: sector.clamp(1, 3),
                    });
                }
            }
            Some(act) => {
                if brake >= 0.30 && act.brake_start.is_none() {
                    act.brake_start = Some(lap_distance);
                }
                if speed_kmh < act.min_kmh && speed_kmh > 10 {
                    act.min_kmh = speed_kmh;
                    act.min_dist = lap_distance;
                    act.min_world_x = world_x;
                    act.min_world_z = world_z;
                    if gear > 0 {
                        act.min_gear = gear;
                    }
                }
                if steer.abs() >= 0.12 {
                    act.steer_weighted_sum += steer;
                    act.steer_samples += 1;
                }

                let wrapped_back = lap_distance + 200.0 < act.start_dist;
                let span_m = if lap_distance >= act.start_dist {
                    lap_distance - act.start_dist
                } else {
                    0.0
                };
                let exited = wrapped_back
                    || span_m > 380.0
                    || (span_m > 28.0 && brake < 0.05 && steer.abs() < 0.10 && throttle >= 0.55);

                if exited {
                    let finished = self.active.take().unwrap();
                    if finished.steer_samples >= 2 && span_m >= 25.0 && !wrapped_back {
                        self.record_completed_corner(finished, lap_distance, session_time_s, lap_invalid);
                        return true;
                    }
                }
            }
        }
        false
    }

    fn record_completed_corner(
        &mut self,
        pass: ActivePass,
        exit_dist: f32,
        now_s: f32,
        lap_invalid: bool,
    ) {
        // In F1 2020: steer -1.0 = full left, +1.0 = full right
        let dir = if pass.steer_weighted_sum < 0.0 { "Left" } else { "Right" };
        let pass_ms = ((now_s - pass.start_time_s).max(0.2) * 1000.0).round() as u32;

        // Match nearest existing corner within 95m of apex
        let match_idx = self
            .corners
            .iter()
            .enumerate()
            .filter(|(_, c)| (c.apex_dist_m - pass.min_dist).abs() <= 95.0)
            .min_by(|(_, a), (_, b)| {
                (a.apex_dist_m - pass.min_dist)
                    .abs()
                    .partial_cmp(&(b.apex_dist_m - pass.min_dist).abs())
                    .unwrap_or(std::cmp::Ordering::Equal)
            })
            .map(|(i, _)| i);

        if let Some(idx) = match_idx {
            let c = &mut self.corners[idx];
            c.direction = dir.into();
            c.sector = pass.sector;
            c.apex_dist_m = (pass.min_dist * 10.0).round() / 10.0;
            c.apex_world_x = pass.min_world_x;
            c.apex_world_z = pass.min_world_z;
            c.entry_dist_m = (pass.start_dist * 10.0).round() / 10.0;
            c.exit_dist_m = (exit_dist * 10.0).round() / 10.0;
            c.last_apex_kmh = Some(pass.min_kmh);
            c.last_time_ms = Some(pass_ms);

            if !lap_invalid {
                let improved = c.best_time_ms.is_none_or(|b| pass_ms < b);
                if improved {
                    c.best_time_ms = Some(pass_ms);
                    c.ref_apex_kmh = Some(pass.min_kmh);
                    c.target_gear = Some(pass.min_gear);
                    if let Some(bs) = pass.brake_start {
                        c.brake_start_m = Some((bs * 10.0).round() / 10.0);
                    }
                } else {
                    if c.brake_start_m.is_none() {
                        c.brake_start_m = pass.brake_start.map(|bs| (bs * 10.0).round() / 10.0);
                    }
                    if c.target_gear.is_none() {
                        c.target_gear = Some(pass.min_gear);
                    }
                    if c.ref_apex_kmh.is_none() {
                        c.ref_apex_kmh = Some(pass.min_kmh);
                    }
                }
            }
            c.delta_ms = c.best_time_ms.map(|b| pass_ms as i32 - b as i32);
        } else {
            // Insert sorted by distance along lap
            let insert_at = self
                .corners
                .partition_point(|c| c.apex_dist_m < pass.min_dist);
            let node = CornerNode {
                id: 0,
                label: String::new(),
                direction: dir.into(),
                sector: pass.sector,
                entry_dist_m: (pass.start_dist * 10.0).round() / 10.0,
                apex_dist_m: (pass.min_dist * 10.0).round() / 10.0,
                exit_dist_m: (exit_dist * 10.0).round() / 10.0,
                apex_world_x: pass.min_world_x,
                apex_world_z: pass.min_world_z,
                brake_start_m: if !lap_invalid {
                    pass.brake_start.map(|bs| (bs * 10.0).round() / 10.0)
                } else {
                    None
                },
                target_gear: if !lap_invalid { Some(pass.min_gear) } else { None },
                ref_apex_kmh: if !lap_invalid { Some(pass.min_kmh) } else { None },
                last_apex_kmh: Some(pass.min_kmh),
                best_time_ms: if !lap_invalid { Some(pass_ms) } else { None },
                last_time_ms: Some(pass_ms),
                delta_ms: Some(0),
                voice_enabled: true,
            };
            self.corners.insert(insert_at, node);
            for (k, c) in self.corners.iter_mut().enumerate() {
                let n = (k + 1) as u8;
                c.id = n;
                c.label = format!("T{n}");
            }
        }
        self.save_cache();
    }

    /// Return the upcoming corner cue and optional voice announcement when crossing lead threshold.
    pub fn next_corner_and_callout(
        &mut self,
        lap_distance: f32,
        speed_kmh: u16,
        pit_status: u8,
        lead_m: f32,
        now: f64,
    ) -> (Option<NextCornerCue>, Option<(u8, String)>) {
        if self.track_length_m < 500 || self.corners.is_empty() || lap_distance < 0.0 {
            return (None, None);
        }
        let len_m = self.track_length_m as f32;
        let mut best_next: Option<(&CornerNode, f32)> = None;
        for c in &self.corners {
            let trigger_ref = c.brake_start_m.unwrap_or(c.apex_dist_m);
            let mut dm = trigger_ref - lap_distance;
            if dm < -10.0 {
                dm += len_m;
            }
            if dm >= 0.0 && best_next.is_none_or(|(_, cur)| dm < cur) {
                best_next = Some((c, dm));
            }
        }

        let Some((c, dist_to_trigger)) = best_next else {
            return (None, None);
        };
        let mut apex_dist = c.apex_dist_m - lap_distance;
        if apex_dist < -10.0 {
            apex_dist += len_m;
        }
        let brake_in = c.brake_start_m.map(|bm| {
            let mut d = bm - lap_distance;
            if d < -10.0 {
                d += len_m;
            }
            d.round()
        });

        let hint = match (c.target_gear, c.ref_apex_kmh, c.brake_start_m) {
            (Some(g), Some(kmh), Some(_)) => format!("{} {}, Gear {}, Apex {} km/h", c.label, c.direction, g, kmh),
            (Some(g), _, None) => format!("{} {}, target Gear {}", c.label, c.direction, g),
            _ => format!("{} {} (learning brake & gear on clean lap)", c.label, c.direction),
        };

        let cue = NextCornerCue {
            id: c.id,
            label: c.label.clone(),
            direction: c.direction.clone(),
            distance_m: apex_dist.round(),
            brake_in_m: brake_in,
            target_gear: c.target_gear,
            ref_apex_kmh: c.ref_apex_kmh,
            last_delta_ms: c.delta_ms,
            hint: hint.clone(),
        };

        let mut callout = None;
        if pit_status == 0
            && speed_kmh >= 85
            && c.voice_enabled
            && dist_to_trigger <= lead_m
            && dist_to_trigger >= 25.0
            && (self.last_announced_id != Some(c.id) || now - self.last_announce_time > 12.0)
        {
            self.last_announced_id = Some(c.id);
            self.last_announce_time = now;
            let spoken = match (c.target_gear, c.brake_start_m, c.ref_apex_kmh) {
                (Some(g), Some(_), Some(kmh)) => format!(
                    "Turn {} {}, brake in {} metres, gear {}, apex {}.",
                    c.id,
                    c.direction.to_lowercase(),
                    dist_to_trigger.round() as i32,
                    g,
                    kmh
                ),
                (Some(g), _, _) => format!(
                    "Turn {} {}, gear {}.",
                    c.id,
                    c.direction.to_lowercase(),
                    g
                ),
                _ => format!("Turn {} {}.", c.id, c.direction.to_lowercase()),
            };
            callout = Some((c.id, spoken));
        }
        (Some(cue), callout)
    }

    fn cache_path(track_id: i8) -> PathBuf {
        data_dir().join("tracks").join(format!("corners_{track_id}.json"))
    }

    fn load_cache(&self) -> Option<Vec<CornerNode>> {
        if self.track_id < 0 {
            return None;
        }
        let raw = fs::read_to_string(Self::cache_path(self.track_id)).ok()?;
        let saved: SavedCornerCache = serde_json::from_str(&raw).ok()?;
        if saved.track_id == self.track_id && saved.track_length_m == self.track_length_m {
            Some(saved.corners)
        } else {
            None
        }
    }

    fn save_cache(&self) {
        if self.track_id < 0 || self.corners.is_empty() {
            return;
        }
        let p = Self::cache_path(self.track_id);
        let payload = SavedCornerCache {
            track_id: self.track_id,
            track_length_m: self.track_length_m,
            corners: self.corners.clone(),
        };
        std::thread::spawn(move || {
            if let Some(dir) = p.parent() {
                let _ = fs::create_dir_all(dir);
            }
            if let Ok(text) = serde_json::to_string_pretty(&payload) {
                let _ = fs::write(p, text);
            }
        });
    }
}
