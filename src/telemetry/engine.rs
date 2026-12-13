//! Full 10-packet F1 2020 Telemetry Engine: exact game data fidelity, 360-slot CircuitMapper,
//! CornerLearner integration, and feature-gated Pit-Wall callouts.

use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, HashMap, HashSet, VecDeque};
use std::fs;
use std::path::PathBuf;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use crate::config::{data_dir, FeatureToggles};
use crate::udp::packets::*;
use crate::udp::tables::*;
use crate::udp::Packet;

use super::corners::{CornerLearner, CornerNode, NextCornerCue};

const TRACK_SLOTS: usize = 360;

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RadioEvent {
    pub key: String,
    pub priority: u8, // 1=urgent, 2=tactical, 3=info
    pub message: String,
    pub lap: u8,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct LapRecord {
    pub timestamp: String,
    pub session_type: String,
    pub track_name: String,
    pub lap_num: u8,
    pub position: u8,
    pub lap_time_sec: f32,
    pub lap_time_fmt: String,
    pub s1_ms: u16,
    pub s2_ms: u16,
    pub s3_ms: u16,
    pub compound: String,
    pub max_wear_pct: f32,
    pub fuel_in_tank_kg: f32,
    pub invalid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct CarSetupSnapshot {
    pub has_setup: bool,
    pub front_wing: u8,
    pub rear_wing: u8,
    pub on_throttle_diff_pct: u8,
    pub off_throttle_diff_pct: u8,
    pub front_camber: f32,
    pub rear_camber: f32,
    pub front_toe: f32,
    pub rear_toe: f32,
    pub front_suspension: u8,
    pub rear_suspension: u8,
    pub front_arb: u8,
    pub rear_arb: u8,
    pub front_ride_height: u8,
    pub rear_ride_height: u8,
    pub brake_pressure_pct: u8,
    pub brake_bias_pct: u8,
    pub ballast: u8,
    pub fuel_load_kg: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct AeroBalanceSnapshot {
    pub high_speed_samples: u32,
    pub low_speed_samples: u32,
    pub high_speed_balance: f32, // -100 understeer .. 0 neutral .. +100 oversteer
    pub low_speed_balance: f32,
    pub verdict: String,
    pub wing_advice: String,
    pub straight_max_kmh: u16,
    pub drs_max_kmh: u16,
    pub bottoming_events: u32,
}

impl Default for AeroBalanceSnapshot {
    fn default() -> Self {
        Self {
            high_speed_samples: 0,
            low_speed_samples: 0,
            high_speed_balance: 0.0,
            low_speed_balance: 0.0,
            verdict: "Collecting Data".into(),
            wing_advice: "Drive flying corners (HS >=165 km/h & LS <165 km/h) to evaluate wing balance".into(),
            straight_max_kmh: 0,
            drs_max_kmh: 0,
            bottoming_events: 0,
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct TyreEnduranceSnapshot {
    pub front_wear_per_lap: f32,
    pub rear_wear_per_lap: f32,
    pub wheel_wear_per_lap: [f32; 4], // RL, RR, FL, FR
    pub projected_stint_laps: Option<f32>,
    pub temp_window_status: String,
    pub endurance_advice: String,
}

impl Default for TyreEnduranceSnapshot {
    fn default() -> Self {
        Self {
            front_wear_per_lap: 0.0,
            rear_wear_per_lap: 0.0,
            wheel_wear_per_lap: [0.0; 4],
            projected_stint_laps: None,
            temp_window_status: "-".into(),
            endurance_advice: "Complete 1 flying lap to measure per-tyre wear rate".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct FuelAnalysisSnapshot {
    pub last_lap_burn_kg: Option<f32>,
    pub avg_burn_per_lap_kg: Option<f32>,
    pub min_burn_kg: Option<f32>,
    pub max_burn_kg: Option<f32>,
    pub est_race_fuel_25_kg: Option<f32>,
    pub est_race_fuel_50_kg: Option<f32>,
    pub est_session_fuel_kg: Option<f32>,
    pub fuel_test_advice: String,
}

impl Default for FuelAnalysisSnapshot {
    fn default() -> Self {
        Self {
            last_lap_burn_kg: None,
            avg_burn_per_lap_kg: None,
            min_burn_kg: None,
            max_burn_kg: None,
            est_race_fuel_25_kg: None,
            est_race_fuel_50_kg: None,
            est_session_fuel_kg: None,
            fuel_test_advice: "Complete 1 full lap to measure exact kg/lap fuel burn".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StintLapPoint {
    pub lap_num: u8,
    pub lap_time_sec: f32,
    pub lap_time_fmt: String,
    pub max_wear_pct: f32,
    pub peak_inner_temp_c: u8,
    pub fuel_burn_kg: Option<f32>,
    pub invalid: bool,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct StintOptSnapshot {
    pub laps: Vec<StintLapPoint>,
    pub pace_deg_sec_per_lap: Option<f32>,
    pub consistency_spread_ms: Option<u32>,
    pub optimal_stint_laps: Option<u8>,
    pub stint_advice: String,
}

impl Default for StintOptSnapshot {
    fn default() -> Self {
        Self {
            laps: Vec::new(),
            pace_deg_sec_per_lap: None,
            consistency_spread_ms: None,
            optimal_stint_laps: None,
            stint_advice: "Complete 2+ clean laps to calculate stint degradation and optimal crossover".into(),
        }
    }
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct ProgrammeTelemetry {
    pub aero: AeroBalanceSnapshot,
    pub tyre_endurance: TyreEnduranceSnapshot,
    pub fuel_analysis: FuelAnalysisSnapshot,
    pub stint: StintOptSnapshot,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct WeatherForecastItem {
    pub time_offset_min: u8,
    pub weather: String,
    pub weather_id: u8,
    pub track_temp_c: i8,
    pub air_temp_c: i8,
}

#[derive(Debug, Clone, Serialize, Deserialize, Default)]
pub struct DriverStanding {
    pub idx: u8,
    pub name: String,
    pub code: String,
    pub team: String,
    pub team_id: u8,
    pub race_number: u8,
    pub is_player: bool,
    pub is_teammate: bool,
    pub position: u8,
    pub grid_position: u8,
    pub pos_gain: i16,
    pub current_lap: u8,
    pub sector: u8,
    pub lap_distance_m: f32,
    pub total_distance_m: f32,
    pub pit_status: u8,
    pub pit_stops: u8,
    pub driver_status: String,
    pub result_status: String,
    pub penalties_sec: u8,
    pub lap_invalid: bool,
    pub tyre_compound: String,
    pub tyre_code: String,
    pub tyre_age: u8,
    pub tyre_wear_max: f32,
    pub last_lap_time: f32,
    pub best_lap_time: f32,
    pub last_lap_fmt: String,
    pub best_lap_fmt: String,
    pub cur_s1_ms: u16,
    pub cur_s2_ms: u16,
    pub best_s1_ms: u16,
    pub best_s2_ms: u16,
    pub best_s3_ms: u16,
    pub s1_fmt: String,
    pub s2_fmt: String,
    pub s3_fmt: String,
    pub gap_to_leader_sec: Option<f32>,
    pub laps_behind_leader: u8,
    pub interval_ahead_sec: Option<f32>,
    pub gap_to_player_sec: Option<f32>,
    pub closing_rate_sps: f32,
    pub speed_kmh: u16,
    pub drs_active: bool,
    pub has_fastest_lap: bool,
    pub fia_flag: String,
    pub world_x: f32,
    pub world_z: f32,
    pub off_track: bool,
    pub is_slow_hazard: bool,
    pub wing_dmg_max: u8,
    pub engine_dmg: u8,
    pub gearbox_dmg: u8,
    pub ers_pct: f32,
    pub ers_mode: String,
    pub fuel_remaining_laps: f32,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct RaceSnapshot {
    pub connected: bool,
    pub session_state: String, // "disconnected" | "paused" | "live"
    pub packets_per_sec: f32,
    pub packet_types_seen: Vec<u8>,

    // Session & Circuit
    pub track_id: i8,
    pub track_name: String,
    pub track_length_m: u16,
    pub session_type: String,
    pub is_race_session: bool,
    pub total_laps: u8,
    pub session_time_sec: f32,
    pub session_elapsed_fmt: String,
    pub session_time_left_sec: u16,
    pub session_time_left_fmt: String,
    pub pit_speed_limit_kmh: u8,
    pub game_paused: bool,
    pub track_temp_c: i8,
    pub air_temp_c: i8,
    pub weather: String,
    pub safety_car: String,
    pub safety_car_delta_sec: f32,
    pub rain_forecast: String,
    pub weather_forecast: Vec<WeatherForecastItem>,
    pub yellow_zones: Vec<f32>,
    pub hazard_alert: String,

    // Player Timing & Sectors
    pub player_name: String,
    pub player_team: String,
    pub position: u8,
    pub grid_position: u8,
    pub active_cars_count: u8,
    pub current_lap: u8,
    pub sector: u8,
    pub pit_status: u8,
    pub pit_stops: u8,
    pub driver_status: String,
    pub current_lap_time: f32,
    pub current_lap_fmt: String,
    pub last_lap_time: f32,
    pub last_lap_fmt: String,
    pub best_lap_time: f32,
    pub best_lap_fmt: String,
    pub cur_s1_ms: u16,
    pub cur_s2_ms: u16,
    pub cur_s1_fmt: String,
    pub cur_s2_fmt: String,
    pub s1_status: String,
    pub s2_status: String,
    pub s3_status: String,
    pub live_delta_sec: Option<f32>,
    pub predicted_lap_fmt: String,
    pub pb_s1_ms: u16,
    pub pb_s2_ms: u16,
    pub pb_s3_ms: u16,
    pub pb_s1_fmt: String,
    pub pb_s2_fmt: String,
    pub pb_s3_fmt: String,
    pub overall_best_s1_ms: u16,
    pub overall_best_s2_ms: u16,
    pub overall_best_s3_ms: u16,
    pub weakest_sector_advice: String,
    pub fastest_lap_driver: String,
    pub fastest_lap_time: f32,
    pub fastest_lap_fmt: String,
    pub speed_trap_driver: String,
    pub speed_trap_kmh: f32,
    pub lap_distance_m: f32,
    pub lap_invalid: bool,
    pub penalties_sec: u8,
    pub gap_ahead_sec: Option<f32>,
    pub gap_behind_sec: Option<f32>,
    pub gap_to_leader_sec: Option<f32>,
    pub closing_ahead_sps: f32,
    pub closing_behind_sps: f32,
    pub rival_ahead_name: String,
    pub rival_behind_name: String,
    pub rival_ahead_tyre: String,
    pub rival_behind_tyre: String,
    pub rival_ahead_penalties: u8,
    pub rival_behind_penalties: u8,
    pub drs_train_detected: bool,
    pub quali_traffic_alert: String,

    // Exact Cockpit Telemetry (Unmodified raw values)
    pub speed_kmh: u16,
    pub throttle_pct: u8,
    pub brake_pct: u8,
    pub clutch_pct: u8,
    pub steer_pct: i16,
    pub rev_lights_pct: u8,
    pub gear: i8,
    pub suggested_gear: i8,
    pub rpm: u16,
    pub idle_rpm: u16,
    pub max_rpm: u16,
    pub max_gears: u8,
    pub g_lat: f32,
    pub g_lon: f32,
    pub g_vert: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
    pub front_wheels_angle_rad: f32,
    pub drs_active: bool,
    pub drs_allowed: bool,
    pub drs_fault: bool,
    pub drs_distance_m: u16,
    pub pit_limiter_active: bool,
    pub wheel_lockup: bool,
    pub wheel_spin: bool,
    pub wheel_lockups: [bool; 4], // RL, RR, FL, FR
    pub wheel_spins: [bool; 4],   // RL, RR, FL, FR
    pub wheel_slip: [f32; 4],
    pub wheel_speed_ms: [f32; 4],
    pub suspension_pos: [f32; 4],
    pub suspension_vel: [f32; 4],
    pub suspension_acc: [f32; 4],
    pub local_vel_ms: [f32; 3],
    pub angular_vel: [f32; 3],
    pub off_track: bool,
    pub world_x: f32,
    pub world_z: f32,
    pub heading_x: f32,
    pub heading_z: f32,
    pub brakes_temp: [u16; 4],
    pub tyres_surface_temp: [u8; 4],
    pub tyres_inner_temp: [u8; 4],
    pub tyres_pressure: [f32; 4],
    pub surface_types: [u8; 4],
    pub surface_names: [String; 4],
    pub engine_temp_c: u16,

    // Status, Tyres, Fuel, ERS, Full Damage
    pub tc_level: u8,
    pub abs_active: bool,
    pub tyre_compound: String,
    pub tyre_code: String,
    pub tyre_age_laps: u8,
    pub tyres_wear: [f32; 4],  // RL, RR, FL, FR
    pub tyres_damage: [u8; 4], // RL, RR, FL, FR
    pub max_tyre_wear: f32,
    pub puncture_detected: bool,
    pub fuel_in_tank_kg: f32,
    pub fuel_capacity_kg: f32,
    pub fuel_remaining_laps: f32,
    pub fuel_burn_per_lap_kg: Option<f32>,
    pub fuel_mix: String,
    pub brake_bias_pct: u8,
    pub ers_percent: f32,
    pub ers_mode: String,
    pub ers_deployed_this_lap_mj: f32,
    pub ers_harvested_mguk_mj: f32,
    pub ers_harvested_mguh_mj: f32,
    pub ers_harvested_this_lap_mj: f32,
    pub ers_lap_allowance_left_mj: f32,
    pub fia_flag: String,
    pub front_left_wing_dmg: u8,
    pub front_right_wing_dmg: u8,
    pub rear_wing_dmg: u8,
    pub engine_dmg: u8,
    pub gearbox_dmg: u8,

    // Setup, Classification, Lobby
    pub car_setup: CarSetupSnapshot,
    pub final_classification: Vec<serde_json::Value>,
    pub lobby_players: Vec<serde_json::Value>,

    // Strategy & Guidance
    pub wear_per_lap_pct: f32,
    pub est_tyre_laps_left: Option<f32>,
    pub fuel_margin_laps: f32,
    pub pit_window_advice: String,
    pub pit_rejoin_advice: String,
    pub pit_rejoin_track_frac: Option<f32>,
    pub next_compound_advice: String,
    pub fuel_advice: String,
    pub ers_advice: String,
    pub setup_balance_advice: String,
    pub overtake_advice: String,
    pub spotter_status: String,
    pub recommendations: Vec<String>,
    pub recent_events: Vec<String>,

    // Grid, Map, Sectors, Corners
    pub leaderboard: Vec<DriverStanding>,
    pub track_outline: Vec<[f32; 2]>,
    pub map_mapped_pct: u8,
    pub s2_start_frac: f32,
    pub s3_start_frac: f32,
    pub corners: Vec<CornerNode>,
    pub next_corner: Option<NextCornerCue>,
    pub programme: ProgrammeTelemetry,
}

impl Default for RaceSnapshot {
    fn default() -> Self {
        Self {
            connected: false,
            session_state: "disconnected".into(),
            packets_per_sec: 0.0,
            packet_types_seen: Vec::new(),
            track_id: -1,
            track_name: "-".into(),
            track_length_m: 0,
            session_type: "-".into(),
            is_race_session: false,
            total_laps: 0,
            session_time_sec: 0.0,
            session_elapsed_fmt: "-".into(),
            session_time_left_sec: 0,
            session_time_left_fmt: "-".into(),
            pit_speed_limit_kmh: 80,
            game_paused: false,
            track_temp_c: 0,
            air_temp_c: 0,
            weather: "-".into(),
            safety_car: "Normal".into(),
            safety_car_delta_sec: 0.0,
            rain_forecast: "No weather data yet".into(),
            weather_forecast: Vec::new(),
            yellow_zones: Vec::new(),
            hazard_alert: "-".into(),
            player_name: "-".into(),
            player_team: "-".into(),
            position: 0,
            grid_position: 0,
            active_cars_count: 0,
            current_lap: 0,
            sector: 1,
            pit_status: 0,
            pit_stops: 0,
            driver_status: "-".into(),
            current_lap_time: 0.0,
            current_lap_fmt: "-".into(),
            last_lap_time: 0.0,
            last_lap_fmt: "-".into(),
            best_lap_time: 0.0,
            best_lap_fmt: "-".into(),
            cur_s1_ms: 0,
            cur_s2_ms: 0,
            cur_s1_fmt: "-".into(),
            cur_s2_fmt: "-".into(),
            s1_status: "none".into(),
            s2_status: "none".into(),
            s3_status: "none".into(),
            live_delta_sec: None,
            predicted_lap_fmt: "-".into(),
            pb_s1_ms: 0,
            pb_s2_ms: 0,
            pb_s3_ms: 0,
            pb_s1_fmt: "-".into(),
            pb_s2_fmt: "-".into(),
            pb_s3_fmt: "-".into(),
            overall_best_s1_ms: 0,
            overall_best_s2_ms: 0,
            overall_best_s3_ms: 0,
            weakest_sector_advice: "-".into(),
            fastest_lap_driver: "-".into(),
            fastest_lap_time: 0.0,
            fastest_lap_fmt: "-".into(),
            speed_trap_driver: "-".into(),
            speed_trap_kmh: 0.0,
            lap_distance_m: 0.0,
            lap_invalid: false,
            penalties_sec: 0,
            gap_ahead_sec: None,
            gap_behind_sec: None,
            gap_to_leader_sec: None,
            closing_ahead_sps: 0.0,
            closing_behind_sps: 0.0,
            rival_ahead_name: "-".into(),
            rival_behind_name: "-".into(),
            rival_ahead_tyre: "-".into(),
            rival_behind_tyre: "-".into(),
            rival_ahead_penalties: 0,
            rival_behind_penalties: 0,
            drs_train_detected: false,
            quali_traffic_alert: "-".into(),
            speed_kmh: 0,
            throttle_pct: 0,
            brake_pct: 0,
            clutch_pct: 0,
            steer_pct: 0,
            rev_lights_pct: 0,
            gear: 0,
            suggested_gear: 0,
            rpm: 0,
            idle_rpm: 3500,
            max_rpm: 13000,
            max_gears: 8,
            g_lat: 0.0,
            g_lon: 0.0,
            g_vert: 0.0,
            yaw: 0.0,
            pitch: 0.0,
            roll: 0.0,
            front_wheels_angle_rad: 0.0,
            drs_active: false,
            drs_allowed: false,
            drs_fault: false,
            drs_distance_m: 0,
            pit_limiter_active: false,
            wheel_lockup: false,
            wheel_spin: false,
            wheel_lockups: [false; 4],
            wheel_spins: [false; 4],
            wheel_slip: [0.0; 4],
            wheel_speed_ms: [0.0; 4],
            suspension_pos: [0.0; 4],
            suspension_vel: [0.0; 4],
            suspension_acc: [0.0; 4],
            local_vel_ms: [0.0; 3],
            angular_vel: [0.0; 3],
            off_track: false,
            world_x: 0.0,
            world_z: 0.0,
            heading_x: 0.0,
            heading_z: 1.0,
            brakes_temp: [0; 4],
            tyres_surface_temp: [0; 4],
            tyres_inner_temp: [0; 4],
            tyres_pressure: [0.0; 4],
            surface_types: [0; 4],
            surface_names: ["-".into(), "-".into(), "-".into(), "-".into()],
            engine_temp_c: 0,
            tc_level: 0,
            abs_active: false,
            tyre_compound: "-".into(),
            tyre_code: "-".into(),
            tyre_age_laps: 0,
            tyres_wear: [0.0; 4],
            tyres_damage: [0; 4],
            max_tyre_wear: 0.0,
            puncture_detected: false,
            fuel_in_tank_kg: 0.0,
            fuel_capacity_kg: 0.0,
            fuel_remaining_laps: 0.0,
            fuel_burn_per_lap_kg: None,
            fuel_mix: "Standard".into(),
            brake_bias_pct: 0,
            ers_percent: 0.0,
            ers_mode: "Medium".into(),
            ers_deployed_this_lap_mj: 0.0,
            ers_harvested_mguk_mj: 0.0,
            ers_harvested_mguh_mj: 0.0,
            ers_harvested_this_lap_mj: 0.0,
            ers_lap_allowance_left_mj: 4.0,
            fia_flag: "None".into(),
            front_left_wing_dmg: 0,
            front_right_wing_dmg: 0,
            rear_wing_dmg: 0,
            engine_dmg: 0,
            gearbox_dmg: 0,
            car_setup: CarSetupSnapshot::default(),
            final_classification: Vec::new(),
            lobby_players: Vec::new(),
            wear_per_lap_pct: 0.0,
            est_tyre_laps_left: None,
            fuel_margin_laps: 0.0,
            pit_window_advice: "Awaiting UDP telemetry...".into(),
            pit_rejoin_advice: "-".into(),
            pit_rejoin_track_frac: None,
            next_compound_advice: "-".into(),
            fuel_advice: "-".into(),
            ers_advice: "-".into(),
            setup_balance_advice: "-".into(),
            overtake_advice: "-".into(),
            spotter_status: "Clear".into(),
            recommendations: Vec::new(),
            recent_events: Vec::new(),
            leaderboard: Vec::new(),
            track_outline: Vec::new(),
            map_mapped_pct: 0,
            s2_start_frac: 0.33,
            s3_start_frac: 0.67,
            corners: Vec::new(),
            next_corner: None,
            programme: ProgrammeTelemetry::default(),
        }
    }
}

pub fn fmt_lap_time(sec: f32) -> String {
    if sec <= 0.0 || sec > 3600.0 || !sec.is_finite() {
        return "-".into();
    }
    let mins = (sec / 60.0).floor() as u32;
    let rem = sec - (mins as f32) * 60.0;
    format!("{mins}:{rem:06.3}")
}

pub fn fmt_sector_ms(ms: u16) -> String {
    if ms == 0 {
        return "-".into();
    }
    format!("{:.3}s", ms as f32 / 1000.0)
}

pub fn fmt_duration_sec(sec: f32) -> String {
    if sec <= 0.0 || !sec.is_finite() {
        return "-".into();
    }
    let total = sec.round() as u32;
    let hrs = total / 3600;
    let mins = (total % 3600) / 60;
    let secs = total % 60;
    if hrs > 0 {
        format!("{hrs}:{mins:02}:{secs:02}")
    } else {
        format!("{mins:02}:{secs:02}")
    }
}

impl RaceSnapshot {
    pub fn has_session_data(&self) -> bool {
        !self.packet_types_seen.is_empty()
            && (self.track_name != "-" || self.current_lap > 0 || !self.leaderboard.is_empty())
    }

    pub fn clone_for_stream(
        &self,
        inc_lb: bool,
        inc_outline: bool,
        inc_corners: bool,
        inc_class: bool,
        inc_prog_laps: bool,
    ) -> Self {
        Self {
            connected: self.connected,
            session_state: self.session_state.clone(),
            packets_per_sec: self.packets_per_sec,
            packet_types_seen: self.packet_types_seen.clone(),
            track_id: self.track_id,
            track_name: self.track_name.clone(),
            track_length_m: self.track_length_m,
            session_type: self.session_type.clone(),
            is_race_session: self.is_race_session,
            total_laps: self.total_laps,
            session_time_sec: self.session_time_sec,
            session_elapsed_fmt: self.session_elapsed_fmt.clone(),
            session_time_left_sec: self.session_time_left_sec,
            session_time_left_fmt: self.session_time_left_fmt.clone(),
            pit_speed_limit_kmh: self.pit_speed_limit_kmh,
            game_paused: self.game_paused,
            track_temp_c: self.track_temp_c,
            air_temp_c: self.air_temp_c,
            weather: self.weather.clone(),
            safety_car: self.safety_car.clone(),
            safety_car_delta_sec: self.safety_car_delta_sec,
            rain_forecast: self.rain_forecast.clone(),
            weather_forecast: self.weather_forecast.clone(),
            yellow_zones: self.yellow_zones.clone(),
            hazard_alert: self.hazard_alert.clone(),
            player_name: self.player_name.clone(),
            player_team: self.player_team.clone(),
            position: self.position,
            grid_position: self.grid_position,
            active_cars_count: self.active_cars_count,
            current_lap: self.current_lap,
            sector: self.sector,
            pit_status: self.pit_status,
            pit_stops: self.pit_stops,
            driver_status: self.driver_status.clone(),
            current_lap_time: self.current_lap_time,
            current_lap_fmt: self.current_lap_fmt.clone(),
            last_lap_time: self.last_lap_time,
            last_lap_fmt: self.last_lap_fmt.clone(),
            best_lap_time: self.best_lap_time,
            best_lap_fmt: self.best_lap_fmt.clone(),
            cur_s1_ms: self.cur_s1_ms,
            cur_s2_ms: self.cur_s2_ms,
            cur_s1_fmt: self.cur_s1_fmt.clone(),
            cur_s2_fmt: self.cur_s2_fmt.clone(),
            s1_status: self.s1_status.clone(),
            s2_status: self.s2_status.clone(),
            s3_status: self.s3_status.clone(),
            live_delta_sec: self.live_delta_sec,
            predicted_lap_fmt: self.predicted_lap_fmt.clone(),
            pb_s1_ms: self.pb_s1_ms,
            pb_s2_ms: self.pb_s2_ms,
            pb_s3_ms: self.pb_s3_ms,
            pb_s1_fmt: self.pb_s1_fmt.clone(),
            pb_s2_fmt: self.pb_s2_fmt.clone(),
            pb_s3_fmt: self.pb_s3_fmt.clone(),
            overall_best_s1_ms: self.overall_best_s1_ms,
            overall_best_s2_ms: self.overall_best_s2_ms,
            overall_best_s3_ms: self.overall_best_s3_ms,
            weakest_sector_advice: self.weakest_sector_advice.clone(),
            fastest_lap_driver: self.fastest_lap_driver.clone(),
            fastest_lap_time: self.fastest_lap_time,
            fastest_lap_fmt: self.fastest_lap_fmt.clone(),
            speed_trap_driver: self.speed_trap_driver.clone(),
            speed_trap_kmh: self.speed_trap_kmh,
            lap_distance_m: self.lap_distance_m,
            lap_invalid: self.lap_invalid,
            penalties_sec: self.penalties_sec,
            gap_ahead_sec: self.gap_ahead_sec,
            gap_behind_sec: self.gap_behind_sec,
            gap_to_leader_sec: self.gap_to_leader_sec,
            closing_ahead_sps: self.closing_ahead_sps,
            closing_behind_sps: self.closing_behind_sps,
            rival_ahead_name: self.rival_ahead_name.clone(),
            rival_behind_name: self.rival_behind_name.clone(),
            rival_ahead_tyre: self.rival_ahead_tyre.clone(),
            rival_behind_tyre: self.rival_behind_tyre.clone(),
            rival_ahead_penalties: self.rival_ahead_penalties,
            rival_behind_penalties: self.rival_behind_penalties,
            drs_train_detected: self.drs_train_detected,
            quali_traffic_alert: self.quali_traffic_alert.clone(),
            speed_kmh: self.speed_kmh,
            throttle_pct: self.throttle_pct,
            brake_pct: self.brake_pct,
            clutch_pct: self.clutch_pct,
            steer_pct: self.steer_pct,
            rev_lights_pct: self.rev_lights_pct,
            gear: self.gear,
            suggested_gear: self.suggested_gear,
            rpm: self.rpm,
            idle_rpm: self.idle_rpm,
            max_rpm: self.max_rpm,
            max_gears: self.max_gears,
            g_lat: self.g_lat,
            g_lon: self.g_lon,
            g_vert: self.g_vert,
            yaw: self.yaw,
            pitch: self.pitch,
            roll: self.roll,
            front_wheels_angle_rad: self.front_wheels_angle_rad,
            drs_active: self.drs_active,
            drs_allowed: self.drs_allowed,
            drs_fault: self.drs_fault,
            drs_distance_m: self.drs_distance_m,
            pit_limiter_active: self.pit_limiter_active,
            wheel_lockup: self.wheel_lockup,
            wheel_spin: self.wheel_spin,
            wheel_lockups: self.wheel_lockups,
            wheel_spins: self.wheel_spins,
            wheel_slip: self.wheel_slip,
            wheel_speed_ms: self.wheel_speed_ms,
            suspension_pos: self.suspension_pos,
            suspension_vel: self.suspension_vel,
            suspension_acc: self.suspension_acc,
            local_vel_ms: self.local_vel_ms,
            angular_vel: self.angular_vel,
            off_track: self.off_track,
            world_x: self.world_x,
            world_z: self.world_z,
            heading_x: self.heading_x,
            heading_z: self.heading_z,
            brakes_temp: self.brakes_temp,
            tyres_surface_temp: self.tyres_surface_temp,
            tyres_inner_temp: self.tyres_inner_temp,
            tyres_pressure: self.tyres_pressure,
            surface_types: self.surface_types,
            surface_names: self.surface_names.clone(),
            engine_temp_c: self.engine_temp_c,
            tc_level: self.tc_level,
            abs_active: self.abs_active,
            tyre_compound: self.tyre_compound.clone(),
            tyre_code: self.tyre_code.clone(),
            tyre_age_laps: self.tyre_age_laps,
            tyres_wear: self.tyres_wear,
            tyres_damage: self.tyres_damage,
            max_tyre_wear: self.max_tyre_wear,
            puncture_detected: self.puncture_detected,
            fuel_in_tank_kg: self.fuel_in_tank_kg,
            fuel_capacity_kg: self.fuel_capacity_kg,
            fuel_remaining_laps: self.fuel_remaining_laps,
            fuel_burn_per_lap_kg: self.fuel_burn_per_lap_kg,
            fuel_mix: self.fuel_mix.clone(),
            brake_bias_pct: self.brake_bias_pct,
            ers_percent: self.ers_percent,
            ers_mode: self.ers_mode.clone(),
            ers_deployed_this_lap_mj: self.ers_deployed_this_lap_mj,
            ers_harvested_mguk_mj: self.ers_harvested_mguk_mj,
            ers_harvested_mguh_mj: self.ers_harvested_mguh_mj,
            ers_harvested_this_lap_mj: self.ers_harvested_this_lap_mj,
            ers_lap_allowance_left_mj: self.ers_lap_allowance_left_mj,
            fia_flag: self.fia_flag.clone(),
            front_left_wing_dmg: self.front_left_wing_dmg,
            front_right_wing_dmg: self.front_right_wing_dmg,
            rear_wing_dmg: self.rear_wing_dmg,
            engine_dmg: self.engine_dmg,
            gearbox_dmg: self.gearbox_dmg,
            car_setup: self.car_setup.clone(),
            final_classification: if inc_class { self.final_classification.clone() } else { Vec::new() },
            lobby_players: if inc_class { self.lobby_players.clone() } else { Vec::new() },
            wear_per_lap_pct: self.wear_per_lap_pct,
            est_tyre_laps_left: self.est_tyre_laps_left,
            fuel_margin_laps: self.fuel_margin_laps,
            pit_window_advice: self.pit_window_advice.clone(),
            pit_rejoin_advice: self.pit_rejoin_advice.clone(),
            pit_rejoin_track_frac: self.pit_rejoin_track_frac,
            next_compound_advice: self.next_compound_advice.clone(),
            fuel_advice: self.fuel_advice.clone(),
            ers_advice: self.ers_advice.clone(),
            setup_balance_advice: self.setup_balance_advice.clone(),
            overtake_advice: self.overtake_advice.clone(),
            spotter_status: self.spotter_status.clone(),
            recommendations: self.recommendations.clone(),
            recent_events: self.recent_events.clone(),
            leaderboard: if inc_lb { self.leaderboard.clone() } else { Vec::new() },
            track_outline: if inc_outline { self.track_outline.clone() } else { Vec::new() },
            map_mapped_pct: self.map_mapped_pct,
            s2_start_frac: self.s2_start_frac,
            s3_start_frac: self.s3_start_frac,
            corners: if inc_corners { self.corners.clone() } else { Vec::new() },
            next_corner: self.next_corner.clone(),
            programme: ProgrammeTelemetry {
                aero: self.programme.aero.clone(),
                tyre_endurance: self.programme.tyre_endurance.clone(),
                fuel_analysis: self.programme.fuel_analysis.clone(),
                stint: StintOptSnapshot {
                    laps: if inc_prog_laps { self.programme.stint.laps.clone() } else { Vec::new() },
                    pace_deg_sec_per_lap: self.programme.stint.pace_deg_sec_per_lap,
                    consistency_spread_ms: self.programme.stint.consistency_spread_ms,
                    optimal_stint_laps: self.programme.stint.optimal_stint_laps,
                    stint_advice: self.programme.stint.stint_advice.clone(),
                },
            },
        }
    }

    pub fn to_engineer_context(&self) -> String {
        if !self.connected && !self.has_session_data() {
            return "TELEMETRY STATUS: Not connected to F1 2020 UDP port 20777 yet (no live data).".into();
        }
        let laps_rem = if self.total_laps > 0 {
            self.total_laps.saturating_sub(self.current_lap) + 1
        } else {
            0
        };
        let ahead = self
            .gap_ahead_sec
            .map(|g| {
                let p = if self.rival_ahead_penalties > 0 {
                    format!(", pen +{}s", self.rival_ahead_penalties)
                } else {
                    String::new()
                };
                format!("{g:.2}s ({}, {}{p})", self.rival_ahead_name, self.rival_ahead_tyre)
            })
            .unwrap_or_else(|| "None (P1 / clean air)".into());
        let behind = self
            .gap_behind_sec
            .map(|g| format!("{g:.2}s ({}, {})", self.rival_behind_name, self.rival_behind_tyre))
            .unwrap_or_else(|| "None".into());
        let tyre_life = self
            .est_tyre_laps_left
            .map(|l| format!("~{l:.1} laps"))
            .unwrap_or_else(|| "insufficient lap data".into());
        let fuel_burn = self
            .fuel_burn_per_lap_kg
            .map(|b| format!("{b:.2} kg/lap"))
            .unwrap_or_else(|| "awaiting 1 full lap".into());

        let cs = &self.car_setup;
        let setup_str = if cs.has_setup {
            format!(
                "Aero F/R {}/{} | Diff {}/{}% | Susp {}/{} (RH {}/{}) | ARB {}/{} | BrkPress {}% Bias {}% | Ballast {}",
                cs.front_wing,
                cs.rear_wing,
                cs.on_throttle_diff_pct,
                cs.off_throttle_diff_pct,
                cs.front_suspension,
                cs.rear_suspension,
                cs.front_ride_height,
                cs.rear_ride_height,
                cs.front_arb,
                cs.rear_arb,
                cs.brake_pressure_pct,
                self.brake_bias_pct,
                cs.ballast
            )
        } else {
            format!("CarSetup packet not yet received (Active Brake Bias: {}%)", self.brake_bias_pct)
        };

        let mut grid_lines = Vec::new();
        for row in &self.leaderboard {
            if row.position == 0 {
                continue;
            }
            let tag = if row.is_player {
                " [YOU]"
            } else if row.is_teammate {
                " [TEAMMATE]"
            } else {
                ""
            };
            let g_ldr = if row.laps_behind_leader > 0 {
                format!("+{}Lap", row.laps_behind_leader)
            } else if let Some(g) = row.gap_to_leader_sec {
                format!("+{g:.2}s")
            } else {
                "No time".into()
            };
            let int_a = row
                .interval_ahead_sec
                .map(|i| format!("Int:{i:.2}s"))
                .unwrap_or_else(|| if row.position == 1 { "Leader".into() } else { "-".into() });
            let pit_tag = if row.pit_status > 0 {
                "IN-PIT".into()
            } else if row.result_status != "Active" && row.result_status != "Invalid" {
                row.result_status.clone()
            } else {
                format!("Pit:{}", row.pit_stops)
            };
            let pen_tag = if row.penalties_sec > 0 {
                format!(" Pen:+{}s", row.penalties_sec)
            } else {
                String::new()
            };
            let lap_ref = if self.is_race_session {
                format!("Last:{}", row.last_lap_fmt)
            } else {
                format!("Best:{}", row.best_lap_fmt)
            };
            grid_lines.push(format!(
                "P{} {}{} ({}) | {} ({}) | Tyre:{}({}L) | {}{} | {}",
                row.position, row.name, tag, row.team, g_ldr, int_a, row.tyre_compound, row.tyre_age, pit_tag, pen_tag, lap_ref
            ));
        }

        let corner_txt = self
            .next_corner
            .as_ref()
            .map(|c| format!("Next Corner: {} ({:.0}m)", c.hint, c.distance_m))
            .unwrap_or_else(|| "Next Corner: Mapping".into());

        let aero = &self.programme.aero;
        let te = &self.programme.tyre_endurance;
        let fa = &self.programme.fuel_analysis;
        let st = &self.programme.stint;
        let prog_str = format!(
            "Aero Verdict: {} (HS {:.1}, LS {:.1}, Samples HS:{} LS:{}) | Wing Advice: {} | Peak Straight/DRS: {}/{} km/h | Bottoming: {}\n\
             Tyre Endurance: Front {:.2}%/L vs Rear {:.2}%/L (Window: {}) | {}\n\
             Fuel Burn: Last {} kg, Avg {} kg/L | {}\n\
             Stint Opt ({} laps): {}",
            aero.verdict,
            aero.high_speed_balance,
            aero.low_speed_balance,
            aero.high_speed_samples,
            aero.low_speed_samples,
            aero.wing_advice,
            aero.straight_max_kmh,
            aero.drs_max_kmh,
            aero.bottoming_events,
            te.front_wear_per_lap,
            te.rear_wear_per_lap,
            te.temp_window_status,
            te.endurance_advice,
            fa.last_lap_burn_kg.map(|v| format!("{v:.2}")).unwrap_or_else(|| "-".into()),
            fa.avg_burn_per_lap_kg.map(|v| format!("{v:.2}")).unwrap_or_else(|| "-".into()),
            fa.fuel_test_advice,
            st.laps.len(),
            st.stint_advice
        );

        format!(
            "Session: {} at {} ({}m) | Time Left: {} | Weather: {} (Track {}C, Air {}C) | Forecast: {}\n\
             Track Status: {} (SC/VSC Delta: {:+.2}s) | Flag: {} | Hazard: {}\n\
             Player ({} - {}): P{} (Grid P{}) | Lap {}/{} ({} laps rem, status: {}) | Last: {} | Best: {} | Pen: {}s\n\
             Sectors PB [S1={}, S2={}, S3={}] | Best [S1={}, S2={}, S3={}] | {}\n\
             Ahead: {} | Behind: {} | DRS Train: {} | {}\n\
             Tyres: {} ({}L) | Wear [RL={:.1}%, RR={:.1}%, FL={:.1}%, FR={:.1}%] | Dmg [RL={}%, RR={}%, FL={}%, FR={}%] | Life (<70%): {}\n\
             InnerTemps [RL={}, RR={}, FL={}, FR={}]C | Brakes [RL={}, RR={}, FL={}, FR={}]C | Surface [{}, {}, {}, {}]\n\
             Fuel: {:.2}/{:.1}kg ({:+.2}L, Burn {}, Mix {}) | ERS: {:.0}% ({}, Deploy {:.2}/4.00 MJ, K/H {:.2}/{:.2} MJ)\n\
             Damage: FL Wing {}%, FR Wing {}%, Rear Wing {}%, Engine {}% ({}C), Gearbox {}% | DRS Fault: {}\n\
             Setup: {}\n\
             PRACTICE PROGRAMME & AERO:\n{}\n\
             Advice: Pit={} | Rejoin={} | Overtake={} | Fuel={} | ERS={} | Balance={}\n\
             TIMING TOWER ({} CARS):\n{}",
            self.session_type, self.track_name, self.track_length_m, self.session_time_left_fmt,
            self.weather, self.track_temp_c, self.air_temp_c, self.rain_forecast,
            self.safety_car, self.safety_car_delta_sec, self.fia_flag, self.hazard_alert,
            self.player_name, self.player_team, self.position, self.grid_position,
            self.current_lap, self.total_laps, laps_rem, self.driver_status,
            self.last_lap_fmt, self.best_lap_fmt, self.penalties_sec,
            self.pb_s1_fmt, self.pb_s2_fmt, self.pb_s3_fmt,
            fmt_sector_ms(self.overall_best_s1_ms), fmt_sector_ms(self.overall_best_s2_ms), fmt_sector_ms(self.overall_best_s3_ms),
            self.weakest_sector_advice,
            ahead, behind, if self.drs_train_detected { "Yes" } else { "No" }, corner_txt,
            self.tyre_compound, self.tyre_age_laps,
            self.tyres_wear[0], self.tyres_wear[1], self.tyres_wear[2], self.tyres_wear[3],
            self.tyres_damage[0], self.tyres_damage[1], self.tyres_damage[2], self.tyres_damage[3],
            tyre_life,
            self.tyres_inner_temp[0], self.tyres_inner_temp[1], self.tyres_inner_temp[2], self.tyres_inner_temp[3],
            self.brakes_temp[0], self.brakes_temp[1], self.brakes_temp[2], self.brakes_temp[3],
            self.surface_names[0], self.surface_names[1], self.surface_names[2], self.surface_names[3],
            self.fuel_in_tank_kg, self.fuel_capacity_kg, self.fuel_remaining_laps, fuel_burn, self.fuel_mix,
            self.ers_percent, self.ers_mode, self.ers_deployed_this_lap_mj, self.ers_harvested_mguk_mj, self.ers_harvested_mguh_mj,
            self.front_left_wing_dmg, self.front_right_wing_dmg, self.rear_wing_dmg, self.engine_dmg, self.engine_temp_c, self.gearbox_dmg,
            self.drs_fault,
            setup_str,
            prog_str,
            self.pit_window_advice, self.pit_rejoin_advice, self.overtake_advice, self.fuel_advice, self.ers_advice, self.setup_balance_advice,
            grid_lines.len(), grid_lines.join("\n")
        )
    }
}

#[derive(Debug, Clone, Serialize, Deserialize)]
struct SavedTrackMap {
    track_id: i8,
    track_length_m: u16,
    s2_start_frac: f32,
    s3_start_frac: f32,
    slots: Vec<(usize, f32, f32)>,
}

pub struct TelemetryEngine {
    pub state: RaceSnapshot,
    pub outline_ver: u64,
    pub corners_ver: u64,
    pub leaderboard_ver: u64,
    pub class_ver: u64,
    pub programme_ver: u64,
    cars: Vec<DriverStanding>,
    participants: HashMap<u8, String>,
    team_names: HashMap<u8, String>,
    team_ids: HashMap<u8, u8>,
    race_numbers: HashMap<u8, u8>,
    dist_trace: HashMap<u8, VecDeque<(f32, f32)>>,
    prev_gap_sample: HashMap<u8, (f64, f32)>,
    pit_counts: HashMap<u8, u8>,
    prev_car_pit: HashMap<u8, u8>,
    prev_car_tyre: HashMap<u8, String>,
    prev_car_pos: HashMap<u8, u8>,
    prev_car_sector: HashMap<u8, u8>,
    prev_car_lap_dist: HashMap<u8, f32>,
    stint_wear_history: BTreeMap<u8, f32>,
    fuel_lap_history: BTreeMap<u8, f32>,
    off_track_since: HashMap<u8, f64>,
    cooldowns: HashMap<String, f64>,

    track_slots: BTreeMap<usize, [f32; 3]>, // [avg_x, avg_z, count]
    last_track_id: i8,
    map_saved: bool,
    last_outline_emit: f64,
    pub corners: CornerLearner,

    session_uid: Option<u64>,
    session_time_s: f32,
    ref_lap_speed_ms: f32,
    pit_speed_limit: u8,
    raw_weather: u8,
    rain_eta_min: Option<u8>,
    packets_seen: HashSet<u8>,
    packet_times: VecDeque<f64>,
    last_packet_mono: Option<Instant>,
    active_on_track: HashSet<u8>,

    prev_sc: u8,
    prev_pos: u8,
    prev_pit_status: u8,
    prev_invalid: bool,
    prev_best_lap: f32,
    prev_penalties: u8,
    prev_lap_num: u8,
    prev_wing_dmg: u8,
    prev_drs_fault: bool,
    prev_puncture: bool,
    prev_flag: i8,
    prev_ahead_idx: Option<u8>,
    prev_ahead_name: String,
    spotter_state: String,
    spotter_since: f64,
    last_throttle: f32,
    last_brake: f32,
    last_steer: f32,
    last_player_sector: u8,
    prev_player_lap_record_lap: u8,
    prev_player_lap_invalid: bool,
    prev_player_s1_ms: u16,
    prev_player_s2_ms: u16,
    cur_lap_trace: Vec<(f32, f32)>,
    best_lap_trace: Vec<(f32, f32)>,
    fastest_lap_car_idx: Option<u8>,
    was_under_1s_behind: bool,
    avg_tyre_inner_c: f32,
    advised_overtake_rival: Option<u8>,
    advised_overtake_kind: String,
    advised_overtake_at: f64,
    advised_penalty_rival: Option<u8>,
    advised_chase_behind_rival: Option<u8>,
    session_greeted: bool,
    lap1_settle_done: bool,
    prev_driver_status: u8,
    prev_s2_ms_seen: u16,
    consecutive_purple_s1: bool,
    clean_lap_streak: u8,
    appreciation_seq: usize,
    player_pit_enter_at: Option<f64>,
    player_pit_enter_wing_dmg: u8,
    wheel_spin_since: Option<f64>,
    player_off_track_since: Option<f64>,
    dry_wet_tyre_since: Option<f64>,
    prev_track_temp_c: Option<i8>,
    lockup_times: VecDeque<f64>,
    prev_s1_ms_seen: u16,
    prev_rain_eta_bucket: Option<u8>,
    aero_setup_key: Option<(u8, u8)>,
    aero_hs_ema: f32,
    aero_ls_ema: f32,
    aero_hs_samples: u32,
    aero_ls_samples: u32,
    aero_straight_max: u16,
    aero_drs_max: u16,
    aero_bottoming_events: u32,
    last_bottoming_at: f64,
    prev_lap_start_fuel: Option<f32>,
    prev_lap_start_wear: Option<[f32; 4]>,
    fuel_lap_burns: Vec<f32>,
    wheel_wear_deltas: Vec<[f32; 4]>,
    stint_peak_inner_c: u8,
    shuffle_bags: HashMap<String, Vec<usize>>,
    shuffle_last: HashMap<String, usize>,
    shuffle_rng: u64,
    last_paced_emit_at: f64,
    last_any_emit_at: f64,
    prev_speed_for_impact: u16,
    spin_since: Option<f64>,
    stationary_since: Option<f64>,
    wrong_way_since: Option<f64>,
    prev_player_lap_dist: f32,
    was_off_or_slow_rejoin: bool,
    track_limits_warnings: u8,
    prev_raw_weather: u8,
    was_raining: bool,
    chequered_flag_seen: bool,
    dirty_air_laps: u8,
    dirty_air_last_lap: u8,
    plan_b_called_stint: bool,
    no_more_stops_called: bool,
    prev_overall_best_ms: u32,
    last_stint_lap_time: f32,
}

impl TelemetryEngine {
    pub fn new() -> Self {
        let mut cars = Vec::with_capacity(22);
        for i in 0..22u8 {
            cars.push(DriverStanding {
                idx: i,
                name: format!("Car #{}", i + 1),
                code: format!("C{:02}", i + 1),
                team: "-".into(),
                driver_status: "-".into(),
                result_status: "Active".into(),
                tyre_compound: "-".into(),
                tyre_code: "-".into(),
                last_lap_fmt: "-".into(),
                best_lap_fmt: "-".into(),
                s1_fmt: "-".into(),
                s2_fmt: "-".into(),
                s3_fmt: "-".into(),
                ers_mode: "-".into(),
                fia_flag: "None".into(),
                ..Default::default()
            });
        }
        Self {
            state: RaceSnapshot::default(),
            outline_ver: 1,
            corners_ver: 1,
            leaderboard_ver: 1,
            class_ver: 1,
            programme_ver: 1,
            cars,
            participants: HashMap::new(),
            team_names: HashMap::new(),
            team_ids: HashMap::new(),
            race_numbers: HashMap::new(),
            dist_trace: HashMap::new(),
            prev_gap_sample: HashMap::new(),
            pit_counts: HashMap::new(),
            prev_car_pit: HashMap::new(),
            prev_car_tyre: HashMap::new(),
            prev_car_pos: HashMap::new(),
            prev_car_sector: HashMap::new(),
            prev_car_lap_dist: HashMap::new(),
            stint_wear_history: BTreeMap::new(),
            fuel_lap_history: BTreeMap::new(),
            off_track_since: HashMap::new(),
            cooldowns: HashMap::new(),
            track_slots: BTreeMap::new(),
            last_track_id: -1,
            map_saved: false,
            last_outline_emit: 0.0,
            corners: CornerLearner::new(),
            session_uid: None,
            session_time_s: 0.0,
            ref_lap_speed_ms: 56.0,
            pit_speed_limit: 80,
            raw_weather: 0,
            rain_eta_min: None,
            packets_seen: HashSet::new(),
            packet_times: VecDeque::with_capacity(256),
            last_packet_mono: None,
            active_on_track: HashSet::new(),
            prev_sc: 0,
            prev_pos: 0,
            prev_pit_status: 0,
            prev_invalid: false,
            prev_best_lap: 0.0,
            prev_penalties: 0,
            prev_lap_num: 0,
            prev_wing_dmg: 0,
            prev_drs_fault: false,
            prev_puncture: false,
            prev_flag: 0,
            prev_ahead_idx: None,
            prev_ahead_name: "-".into(),
            spotter_state: "Clear".into(),
            spotter_since: 0.0,
            last_throttle: 0.0,
            last_brake: 0.0,
            last_steer: 0.0,
            last_player_sector: 1,
            prev_player_lap_record_lap: 0,
            prev_player_lap_invalid: false,
            prev_player_s1_ms: 0,
            prev_player_s2_ms: 0,
            cur_lap_trace: Vec::with_capacity(256),
            best_lap_trace: Vec::with_capacity(256),
            fastest_lap_car_idx: None,
            was_under_1s_behind: false,
            avg_tyre_inner_c: 0.0,
            advised_overtake_rival: None,
            advised_overtake_kind: String::new(),
            advised_overtake_at: 0.0,
            advised_penalty_rival: None,
            advised_chase_behind_rival: None,
            session_greeted: false,
            lap1_settle_done: false,
            prev_driver_status: 255,
            prev_s2_ms_seen: 0,
            consecutive_purple_s1: false,
            clean_lap_streak: 0,
            appreciation_seq: 0,
            player_pit_enter_at: None,
            player_pit_enter_wing_dmg: 0,
            wheel_spin_since: None,
            player_off_track_since: None,
            dry_wet_tyre_since: None,
            prev_track_temp_c: None,
            lockup_times: VecDeque::with_capacity(8),
            prev_s1_ms_seen: 0,
            prev_rain_eta_bucket: None,
            aero_setup_key: None,
            aero_hs_ema: 0.0,
            aero_ls_ema: 0.0,
            aero_hs_samples: 0,
            aero_ls_samples: 0,
            aero_straight_max: 0,
            aero_drs_max: 0,
            aero_bottoming_events: 0,
            last_bottoming_at: 0.0,
            prev_lap_start_fuel: None,
            prev_lap_start_wear: None,
            fuel_lap_burns: Vec::new(),
            wheel_wear_deltas: Vec::new(),
            stint_peak_inner_c: 0,
            shuffle_bags: HashMap::new(),
            shuffle_last: HashMap::new(),
            shuffle_rng: 0x9E37_79B9_7F4A_7C15,
            last_paced_emit_at: 0.0,
            last_any_emit_at: 0.0,
            prev_speed_for_impact: 0,
            spin_since: None,
            stationary_since: None,
            wrong_way_since: None,
            prev_player_lap_dist: 0.0,
            was_off_or_slow_rejoin: false,
            track_limits_warnings: 0,
            prev_raw_weather: 0,
            was_raining: false,
            chequered_flag_seen: false,
            dirty_air_laps: 0,
            dirty_air_last_lap: 0,
            plan_b_called_stint: false,
            no_more_stops_called: false,
            prev_overall_best_ms: 0,
            last_stint_lap_time: 0.0,
        }
    }

    fn bag_pick(&mut self, cat: &str, len: usize) -> usize {
        if len <= 1 {
            return 0;
        }
        let bag = self.shuffle_bags.entry(cat.into()).or_default();
        if bag.is_empty() {
            let mut items: Vec<usize> = (0..len).collect();
            let mut x = self.shuffle_rng ^ (len as u64).wrapping_mul(0x517cc1b727220a95);
            for i in (1..items.len()).rev() {
                x ^= x << 13;
                x ^= x >> 7;
                x ^= x << 17;
                let j = (x as usize) % (i + 1);
                items.swap(i, j);
            }
            self.shuffle_rng = x.max(1);
            if let Some(&prev) = self.shuffle_last.get(cat) {
                if items.last() == Some(&prev) && items.len() >= 2 {
                    let last_idx = items.len() - 1;
                    items.swap(0, last_idx);
                }
            }
            *bag = items;
        }
        let pick = bag.pop().unwrap_or(0);
        self.shuffle_last.insert(cat.into(), pick);
        pick
    }

    fn player_call_name(&self) -> String {
        let nm = self.state.player_name.trim();
        if !nm.is_empty() && nm != "-" && !nm.starts_with("Car #") {
            nm.to_string()
        } else {
            "mate".into()
        }
    }

    fn sector_status_color(cur_or_pb: u16, pb: u16, overall: u16) -> &'static str {
        if cur_or_pb == 0 {
            "none"
        } else if overall > 0 && cur_or_pb <= overall {
            "purple"
        } else if pb == 0 || cur_or_pb <= pb {
            "green"
        } else {
            "yellow"
        }
    }

    fn interpolate_trace_time(trace: &[(f32, f32)], dist_m: f32) -> Option<f32> {
        if trace.len() < 2 {
            return None;
        }
        let first = trace.first()?;
        let last = trace.last()?;
        if dist_m <= first.0 {
            return Some(first.1);
        }
        if dist_m >= last.0 {
            return None;
        }
        let idx = trace.partition_point(|&(d, _)| d < dist_m);
        if idx == 0 || idx >= trace.len() {
            return None;
        }
        let (d0, t0) = trace[idx - 1];
        let (d1, t1) = trace[idx];
        let span = (d1 - d0).max(0.1);
        let frac = ((dist_m - d0) / span).clamp(0.0, 1.0);
        Some(t0 + frac * (t1 - t0))
    }

    fn now_epoch_f64() -> f64 {
        SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(0.0)
    }

    pub fn refresh_connection_health(&mut self) -> bool {
        let prev_pps = self.state.packets_per_sec;
        let prev_conn = self.state.connected;
        let prev_state = self.state.session_state.clone();
        let now = Self::now_epoch_f64();
        while let Some(&front) = self.packet_times.front() {
            if now - front > 2.0 {
                self.packet_times.pop_front();
            } else {
                break;
            }
        }
        self.state.packets_per_sec = ((self.packet_times.len() as f32) / 2.0 * 10.0).round() / 10.0;
        let stale = self
            .last_packet_mono
            .is_none_or(|t| t.elapsed().as_secs_f32() > 3.5);
        self.state.connected = !stale;
        self.state.session_state = if !self.state.connected {
            "disconnected".into()
        } else if self.state.game_paused {
            "paused".into()
        } else {
            "live".into()
        };
        prev_conn != self.state.connected
            || prev_state != self.state.session_state
            || (prev_pps - self.state.packets_per_sec).abs() >= 0.9
    }

    fn emit(&mut self, out: &mut Vec<RadioEvent>, key: &str, prio: u8, msg: String, cd: f64, now: f64) {
        if let Some(&last) = self.cooldowns.get(key) {
            if now - last < cd {
                return;
            }
        }
        self.cooldowns.insert(key.into(), now);
        self.last_any_emit_at = now;
        out.push(RadioEvent {
            key: key.into(),
            priority: prio,
            message: msg.clone(),
            lap: self.state.current_lap,
        });
        if !msg.starts_with("__AI_BRIEFING__") {
            let entry = format!("L{} {}", self.state.current_lap, msg);
            if self.state.recent_events.len() >= 14 {
                self.state.recent_events.remove(0);
            }
            self.state.recent_events.push(entry);
        }
    }

    fn emit_paced(&mut self, out: &mut Vec<RadioEvent>, key: &str, prio: u8, msg: String, cd: f64, global_gap: f64, now: f64) {
        let pace_t = if self.session_time_s > 0.0 { self.session_time_s as f64 } else { now };
        if pace_t < self.last_paced_emit_at {
            self.last_paced_emit_at = 0.0;
        }
        if prio > 0 && self.last_paced_emit_at > 0.0 && pace_t - self.last_paced_emit_at < global_gap {
            return;
        }
        let prev_len = out.len();
        self.emit(out, key, prio, msg, cd, now);
        if out.len() > prev_len {
            self.last_paced_emit_at = pace_t;
        }
    }

    pub fn ingest_packet(
        &mut self,
        pkt: Packet,
        features: &FeatureToggles,
    ) -> (Vec<RadioEvent>, Option<LapRecord>) {
        let now = Self::now_epoch_f64();
        self.last_packet_mono = Some(Instant::now());
        self.packet_times.push_back(now);
        if self.packet_times.len() > 240 {
            self.packet_times.pop_front();
        }
        self.refresh_connection_health();

        let header = match &pkt {
            Packet::Motion(p) => p.header,
            Packet::Session(p) => p.header,
            Packet::LapData(p) => p.header,
            Packet::Event(p) => p.header,
            Packet::Participants(p) => p.header,
            Packet::CarSetup(p) => p.header,
            Packet::CarTelemetry(p) => p.header,
            Packet::CarStatus(p) => p.header,
            Packet::FinalClassification(p) => p.header,
            Packet::LobbyInfo(p) => p.header,
        };

        self.packets_seen.insert(header.packet_id);
        let mut seen: Vec<u8> = self.packets_seen.iter().copied().collect();
        seen.sort_unstable();
        self.state.packet_types_seen = seen;

        if header.session_uid != 0 && self.session_uid != Some(header.session_uid) {
            self.reset_session_state(header.session_uid);
        }
        if header.session_time > 0.0 {
            self.session_time_s = header.session_time;
            self.state.session_time_sec = (header.session_time * 1000.0).round() / 1000.0;
            self.state.session_elapsed_fmt = fmt_duration_sec(header.session_time);
        }

        let p_idx = header.player_car_index;
        let mut out = Vec::new();
        let mut lap_rec = None;

        match pkt {
            Packet::Motion(p) => self.handle_motion(p, p_idx, features, &mut out, now),
            Packet::Session(p) => self.handle_session(p, features, &mut out, now),
            Packet::Participants(p) => self.handle_participants(p, p_idx),
            Packet::LapData(p) => {
                lap_rec = self.handle_lap_data(p, p_idx, features, &mut out, now);
            }
            Packet::CarSetup(p) => self.handle_car_setup(p, p_idx),
            Packet::CarTelemetry(p) => self.handle_car_telemetry(p, p_idx, features, &mut out, now),
            Packet::CarStatus(p) => self.handle_car_status(p, p_idx, features, &mut out, now),
            Packet::Event(p) => self.handle_event(p, p_idx, features, &mut out, now),
            Packet::FinalClassification(p) => self.handle_final_classification(p),
            Packet::LobbyInfo(p) => self.handle_lobby_info(p),
        }

        (out, lap_rec)
    }

    fn reset_session_state(&mut self, uid: u64) {
        self.session_uid = Some(uid);
        self.dist_trace.clear();
        self.prev_gap_sample.clear();
        self.pit_counts.clear();
        self.prev_car_pit.clear();
        self.prev_car_tyre.clear();
        self.prev_car_pos.clear();
        self.prev_car_sector.clear();
        self.prev_car_lap_dist.clear();
        self.stint_wear_history.clear();
        self.fuel_lap_history.clear();
        self.off_track_since.clear();
        self.cooldowns.clear();
        self.active_on_track.clear();
        self.prev_sc = 0;
        self.prev_pos = 0;
        self.prev_pit_status = 0;
        self.prev_invalid = false;
        self.prev_best_lap = 0.0;
        self.prev_penalties = 0;
        self.prev_lap_num = 0;
        self.prev_wing_dmg = 0;
        self.prev_drs_fault = false;
        self.prev_puncture = false;
        self.prev_flag = 0;
        self.prev_ahead_idx = None;
        self.prev_ahead_name = "-".into();
        self.spotter_state = "Clear".into();
        self.prev_player_lap_record_lap = 0;
        self.cur_lap_trace.clear();
        self.best_lap_trace.clear();
        self.fastest_lap_car_idx = None;
        self.was_under_1s_behind = false;
        self.avg_tyre_inner_c = 0.0;
        self.advised_overtake_rival = None;
        self.advised_overtake_kind.clear();
        self.advised_overtake_at = 0.0;
        self.advised_penalty_rival = None;
        self.advised_chase_behind_rival = None;
        self.session_greeted = false;
        self.lap1_settle_done = false;
        self.prev_driver_status = 255;
        self.prev_s2_ms_seen = 0;
        self.consecutive_purple_s1 = false;
        self.clean_lap_streak = 0;
        self.appreciation_seq = 0;
        self.player_pit_enter_at = None;
        self.player_pit_enter_wing_dmg = 0;
        self.wheel_spin_since = None;
        self.player_off_track_since = None;
        self.dry_wet_tyre_since = None;
        self.prev_track_temp_c = None;
        self.lockup_times.clear();
        self.prev_s1_ms_seen = 0;
        self.prev_rain_eta_bucket = None;
        self.state.weather_forecast.clear();
        self.state.live_delta_sec = None;
        self.state.predicted_lap_fmt = "-".into();
        self.state.pit_rejoin_track_frac = None;
        self.state.final_classification.clear();
        self.state.recent_events.clear();
        self.class_ver = self.class_ver.wrapping_add(1);
        self.leaderboard_ver = self.leaderboard_ver.wrapping_add(1);
        self.state.fuel_burn_per_lap_kg = None;
        self.state.wear_per_lap_pct = 0.0;
        self.state.est_tyre_laps_left = None;
        self.reset_aero_accumulators();
        self.aero_setup_key = None;
        self.prev_lap_start_fuel = None;
        self.prev_lap_start_wear = None;
        self.fuel_lap_burns.clear();
        self.wheel_wear_deltas.clear();
        self.stint_peak_inner_c = 0;
        self.state.programme = ProgrammeTelemetry::default();
        self.programme_ver = self.programme_ver.wrapping_add(1);
        self.prev_speed_for_impact = 0;
        self.spin_since = None;
        self.stationary_since = None;
        self.wrong_way_since = None;
        self.prev_player_lap_dist = 0.0;
        self.was_off_or_slow_rejoin = false;
        self.track_limits_warnings = 0;
        self.prev_raw_weather = 0;
        self.was_raining = false;
        self.chequered_flag_seen = false;
        self.dirty_air_laps = 0;
        self.dirty_air_last_lap = 0;
        self.plan_b_called_stint = false;
        self.no_more_stops_called = false;
        self.prev_overall_best_ms = 0;
        self.last_stint_lap_time = 0.0;
    }

    fn driver_name_for(&self, idx: u8, fallback_pos: u8) -> String {
        if let Some(n) = self.participants.get(&idx) {
            if !n.is_empty() {
                return n.clone();
            }
        }
        if fallback_pos > 0 {
            format!("P{fallback_pos}")
        } else {
            format!("Car #{}", idx + 1)
        }
    }

    fn map_cache_path(track_id: i8) -> PathBuf {
        data_dir().join("tracks").join(format!("map_{track_id}.json"))
    }

    fn load_track_map(&mut self, track_id: i8, track_len: u16) {
        let Ok(raw) = fs::read_to_string(Self::map_cache_path(track_id)) else { return };
        let Ok(saved) = serde_json::from_str::<SavedTrackMap>(&raw) else { return };
        if saved.track_id == track_id && saved.track_length_m == track_len {
            self.state.s2_start_frac = saved.s2_start_frac;
            self.state.s3_start_frac = saved.s3_start_frac;
            for (k, x, z) in saved.slots {
                if k < TRACK_SLOTS {
                    self.track_slots.insert(k, [x, z, 4.0]);
                }
            }
            self.rebuild_outline(Self::now_epoch_f64(), true);
            if self.track_slots.len() >= (TRACK_SLOTS as f32 * 0.90) as usize {
                self.map_saved = true;
            }
        }
    }

    fn save_track_map(&mut self) {
        if self.last_track_id < 0 || self.state.track_length_m < 500 {
            return;
        }
        let slots: Vec<(usize, f32, f32)> = self
            .track_slots
            .iter()
            .map(|(&k, &[x, z, _])| (k, (x * 10.0).round() / 10.0, (z * 10.0).round() / 10.0))
            .collect();
        let saved = SavedTrackMap {
            track_id: self.last_track_id,
            track_length_m: self.state.track_length_m,
            s2_start_frac: self.state.s2_start_frac,
            s3_start_frac: self.state.s3_start_frac,
            slots,
        };
        let p = Self::map_cache_path(self.last_track_id);
        if let Ok(txt) = serde_json::to_string(&saved) {
            self.map_saved = true;
            std::thread::spawn(move || {
                if let Some(dir) = p.parent() {
                    let _ = fs::create_dir_all(dir);
                }
                let _ = fs::write(p, txt);
            });
        }
    }

    fn rebuild_outline(&mut self, now: f64, force: bool) {
        let len = self.track_slots.len();
        self.state.map_mapped_pct = ((len as f32 / TRACK_SLOTS as f32) * 100.0).round().clamp(0.0, 100.0) as u8;
        let grown_big = len >= self.state.track_outline.len().saturating_add(24) || (len >= 306 && !self.map_saved);
        if !force && !grown_big && now - self.last_outline_emit < 0.45 {
            return;
        }
        self.last_outline_emit = now;
        if len < 12 {
            return;
        }
        let pts: Vec<[f32; 2]> = if len >= (TRACK_SLOTS as f32 * 0.85) as usize {
            let mut out = Vec::with_capacity(TRACK_SLOTS);
            for k in 0..TRACK_SLOTS {
                if let Some(&[x, z, _]) = self.track_slots.get(&k) {
                    out.push([(x * 10.0).round() / 10.0, (z * 10.0).round() / 10.0]);
                    continue;
                }
                let lo = (1..TRACK_SLOTS)
                    .find(|j| self.track_slots.contains_key(&((k + TRACK_SLOTS - j) % TRACK_SLOTS)))
                    .unwrap_or(1);
                let hi = (1..TRACK_SLOTS)
                    .find(|j| self.track_slots.contains_key(&((k + j) % TRACK_SLOTS)))
                    .unwrap_or(1);
                let p0 = self.track_slots[&((k + TRACK_SLOTS - lo) % TRACK_SLOTS)];
                let p1 = self.track_slots[&((k + hi) % TRACK_SLOTS)];
                let t = lo as f32 / (lo + hi) as f32;
                out.push([
                    ((p0[0] + (p1[0] - p0[0]) * t) * 10.0).round() / 10.0,
                    ((p0[1] + (p1[1] - p0[1]) * t) * 10.0).round() / 10.0,
                ]);
            }
            out
        } else {
            self.track_slots
                .values()
                .map(|&[x, z, _]| [(x * 10.0).round() / 10.0, (z * 10.0).round() / 10.0])
                .collect()
        };

        if pts.len() >= 180 {
            let before = self.corners.corners.len();
            self.corners.seed_from_spline(&pts, self.state.s2_start_frac, self.state.s3_start_frac);
            if self.corners.corners.len() != before || self.state.corners.len() != self.corners.corners.len() {
                self.state.corners = self.corners.corners.clone();
                self.corners_ver = self.corners_ver.wrapping_add(1);
            }
        }
        self.state.track_outline = pts;
        self.outline_ver = self.outline_ver.wrapping_add(1);
        if !self.map_saved && len >= (TRACK_SLOTS as f32 * 0.94) as usize {
            self.save_track_map();
        }
    }

    fn estimate_time_gap(&self, ahead_idx: u8, ahead_dist: f32, behind_dist: f32) -> f32 {
        let diff_m = ahead_dist - behind_dist;
        if diff_m <= 0.0 {
            return 0.0;
        }
        if let Some(trace) = self.dist_trace.get(&ahead_idx) {
            if trace.len() >= 2 && trace[0].0 <= behind_dist && behind_dist <= trace[trace.len() - 1].0 {
                for j in (1..trace.len()).rev() {
                    let (d1, t1) = trace[j - 1];
                    let (d2, t2) = trace[j];
                    if d1 <= behind_dist && behind_dist <= d2 {
                        let span = (d2 - d1).max(0.01);
                        let frac = (behind_dist - d1) / span;
                        let crossed = t1 + frac * (t2 - t1);
                        let dt = self.session_time_s - crossed;
                        if (0.0..=150.0).contains(&dt) {
                            return (dt * 1000.0).round() / 1000.0;
                        }
                        break;
                    }
                }
            }
        }
        let est = diff_m / self.ref_lap_speed_ms.max(32.0);
        (est * 1000.0).round() / 1000.0
    }

    fn handle_motion(
        &mut self,
        pkt: PacketMotionData,
        p_idx: u8,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) {
        let track_len = self.state.track_length_m as f32;
        for i in 0..22usize {
            let cm = &pkt.car_motion_data[i];
            let wx = cm.world_position_x;
            let wz = cm.world_position_z;
            let car = &mut self.cars[i];
            car.world_x = (wx * 10.0).round() / 10.0;
            car.world_z = (wz * 10.0).round() / 10.0;

            if track_len > 500.0
                && car.pit_status == 0
                && car.lap_distance_m > 1.0
                && car.speed_kmh >= 35
                && !car.off_track
                && (wx.abs() > 0.01 || wz.abs() > 0.01)
            {
                let frac = (car.lap_distance_m.rem_euclid(track_len)) / track_len;
                let slot = ((frac * TRACK_SLOTS as f32) as usize) % TRACK_SLOTS;
                let entry = self.track_slots.entry(slot).or_insert([wx, wz, 0.0]);
                let n = entry[2].min(7.0);
                entry[0] = (entry[0] * n + wx) / (n + 1.0);
                entry[1] = (entry[1] * n + wz) / (n + 1.0);
                entry[2] = n + 1.0;
            }
        }
        if self.track_slots.len() >= 12 {
            self.rebuild_outline(now, false);
        }

        let Some(me) = pkt.car_motion_data.get(p_idx as usize) else { return };
        self.state.world_x = (me.world_position_x * 10.0).round() / 10.0;
        self.state.world_z = (me.world_position_z * 10.0).round() / 10.0;
        self.state.g_lat = (me.g_force_lateral * 100.0).round() / 100.0;
        self.state.g_lon = (me.g_force_longitudinal * 100.0).round() / 100.0;
        self.state.g_vert = (me.g_force_vertical * 100.0).round() / 100.0;
        self.state.yaw = (me.yaw * 1000.0).round() / 1000.0;
        self.state.pitch = (me.pitch * 1000.0).round() / 1000.0;
        self.state.roll = (me.roll * 1000.0).round() / 1000.0;
        self.state.front_wheels_angle_rad = (pkt.front_wheels_angle * 1000.0).round() / 1000.0;
        self.state.suspension_pos = pkt.suspension_position;
        self.state.suspension_vel = pkt.suspension_velocity;
        self.state.suspension_acc = pkt.suspension_acceleration;
        self.state.local_vel_ms = pkt.local_velocity;
        self.state.angular_vel = pkt.angular_velocity;
        self.state.wheel_speed_ms = pkt.wheel_speed;
        self.state.wheel_slip = pkt.wheel_slip;

        let fx = me.world_forward_dir_x as f32 / 32767.0;
        let fz = me.world_forward_dir_z as f32 / 32767.0;
        let rx = me.world_right_dir_x as f32 / 32767.0;
        let rz = me.world_right_dir_z as f32 / 32767.0;
        if (fx * fx + fz * fz) >= 0.05 {
            self.state.heading_x = (fx * 1000.0).round() / 1000.0;
            self.state.heading_z = (fz * 1000.0).round() / 1000.0;
        }

        // Per-wheel lockup & wheelspin detection directly from Motion wheelSlip[RL,RR,FL,FR]
        for w in 0..4 {
            self.state.wheel_lockups[w] =
                self.state.brake_pct >= 35 && self.state.speed_kmh >= 55 && pkt.wheel_slip[w] <= -0.50;
            self.state.wheel_spins[w] =
                self.state.throttle_pct >= 60 && self.state.speed_kmh >= 45 && pkt.wheel_slip[w] >= 0.58;
        }
        self.state.wheel_lockup = self.state.wheel_lockups[2] || self.state.wheel_lockups[3];
        self.state.wheel_spin = self.state.wheel_spins[0] || self.state.wheel_spins[1];
        if self.state.wheel_lockup && features.tyre_temp_wear {
            while let Some(&front_t) = self.lockup_times.front() {
                if now - front_t > 20.0 {
                    self.lockup_times.pop_front();
                } else {
                    break;
                }
            }
            if self.lockup_times.back().is_none_or(|&t| now - t >= 2.5) {
                self.lockup_times.push_back(now);
            }
            if self.lockup_times.len() >= 2 {
                let target_bb = self.state.brake_bias_pct.saturating_sub(2).max(50);
                let idx = self.bag_pick("brake_bias_shift_rear", 2);
                let msg = if idx == 0 {
                    format!("Repeated front locking! Move brake bias rearward to {target_bb} percent.")
                } else {
                    "Fronts locking up easily now, shift brake bias rearward a couple of clicks.".into()
                };
                self.emit(out, "brake_lockup_repeat", 2, msg, 35.0, now);
            } else {
                let drv = self.player_call_name();
                let msg = match self.bag_pick("brake_lockup", 3) {
                    0 => "Front locking under braking, ease pressure or move brake bias rearward.".into(),
                    1 => format!("Big puff of smoke on the front left, {drv}. Watch for a flat spot."),
                    _ => "Careful on the brake pedal, fronts locking up in the slow corners.".into(),
                };
                self.emit(out, "brake_lockup", 2, msg, 45.0, now);
            }
        }
        if self.state.wheel_spin && self.state.pit_status == 0 && features.tyre_temp_wear {
            let since = *self.wheel_spin_since.get_or_insert(now);
            if now - since >= 0.35 {
                let drv = self.player_call_name();
                let msg = if self.raw_weather >= 3 && (1..=3).contains(&self.state.gear) {
                    match self.bag_pick("short_shift_rain", 2) {
                        0 => format!("Try short-shifting out of the slow corners, {drv}. Keep the torque smooth on the exit."),
                        _ => "Traction is sketchy out there, shift up early in second and third gear.".into(),
                    }
                } else {
                    match self.bag_pick("wheel_spin_warn", 3) {
                        0 => "Heavy rear wheelspin on exit, smooth the throttle pickup to save rear grip.".into(),
                        1 => format!("Lighting up the rears on exit, {drv}. Be gentler on the right foot."),
                        _ => "Too much wheelspin out of the hairpins, you're chewing through the rear tyres.".into(),
                    }
                };
                let key = if self.raw_weather >= 3 && (1..=3).contains(&self.state.gear) { "short_shift_rain" } else { "wheel_spin_warn" };
                self.emit(out, key, 2, msg, 45.0, now);
            }
        } else {
            self.wheel_spin_since = None;
        }

        // Category H & J: Incident Detection (Heavy Impact, Spin, Kerb/Wall) from Motion G-Force & Yaw
        let drv = self.player_call_name();
        let speed_drop = self.prev_speed_for_impact.saturating_sub(self.state.speed_kmh);
        if self.state.pit_status == 0 && self.state.current_lap >= 1 {
            if (self.state.g_lon.abs() >= 4.5 || self.state.g_lat.abs() >= 4.8 || self.state.g_vert.abs() >= 4.2) && speed_drop >= 45 && features.damage_alerts {
                let msg = match self.bag_pick("heavy_impact", 3) {
                    0 => format!("Big impact, {drv}, are you okay? Give me a radio check, checking car telemetry now."),
                    1 => "Heavy hit! Tell me you're alright, mate. Let's see if the car can still roll.".into(),
                    _ => "Whoa, hard shunt. Are you okay? Checking wing and suspension damage now.".into(),
                };
                self.emit(out, "heavy_impact", 0, msg, 25.0, now);
            } else if self.state.speed_kmh >= 35 && pkt.angular_velocity[1].abs() >= 1.85 && pkt.wheel_slip[0].max(pkt.wheel_slip[1]) >= 0.65 && features.track_hazards {
                let since = *self.spin_since.get_or_insert(now);
                if now - since >= 0.25 {
                    let msg = match self.bag_pick("spin_detected", 3) {
                        0 => "Spin detected! Lock the brakes, hold it, check traffic before you rejoin.".into(),
                        1 => format!("You've spun it, {drv}. Stay on the brakes, wait for a clean gap, then get going."),
                        _ => "Easy, easy, get it straightened out. Watch cars coming through behind.".into(),
                    };
                    self.emit(out, "spin_detected", 0, msg, 18.0, now);
                }
            } else {
                self.spin_since = None;
            }
            if (self.raw_weather >= 3 || self.state.front_left_wing_dmg.max(self.state.front_right_wing_dmg) >= 5)
                && self.state.speed_kmh >= 85
                && self.state.speed_kmh <= 215
                && self.state.g_vert.abs() >= 1.95
                && features.track_hazards
            {
                let msg = match self.bag_pick("kerb_avoid_warn", 2) {
                    0 => format!("Stay off the painted kerbs, {drv}, they're like ice right now."),
                    _ => "Keep it off the big sausage kerbs, protect that floor and front wing.".into(),
                };
                self.emit_paced(out, "kerb_avoid_warn", 2, msg, 65.0, 3.5, now);
            }
            if features.tyre_temp_wear && (self.state.wheel_lockups[0] || self.state.wheel_lockups[1]) && self.raw_weather >= 3 {
                self.emit_paced(
                    out,
                    "brake_bias_fwd",
                    2,
                    "Track is getting slick, move brake bias forward one or two percent to stop the rears locking.".into(),
                    55.0,
                    3.5,
                    now,
                );
            }
        }
        self.prev_speed_for_impact = self.state.speed_kmh;

        // Aero Balance & Straight-Line Speed sampling (real Motion + Telemetry sensors, zero fake data)
        let wing_dmg = self
            .state
            .front_left_wing_dmg
            .max(self.state.front_right_wing_dmg)
            .max(self.state.rear_wing_dmg);
        if self.state.pit_status == 0 && !self.state.off_track && self.state.speed_kmh >= 65 && wing_dmg < 5 {
            if self.last_throttle >= 0.95 && self.last_brake <= 0.02 && self.last_steer.abs() <= 0.08 && self.state.speed_kmh >= 210 {
                if self.state.drs_active {
                    if self.state.speed_kmh > self.aero_drs_max {
                        self.aero_drs_max = self.state.speed_kmh;
                    }
                } else if self.state.speed_kmh > self.aero_straight_max {
                    self.aero_straight_max = self.state.speed_kmh;
                }
            }
            if self.state.speed_kmh >= 235 && self.state.g_vert.abs() >= 2.2 && (now - self.last_bottoming_at >= 1.5) {
                self.last_bottoming_at = now;
                self.aero_bottoming_events = self.aero_bottoming_events.saturating_add(1);
            }
            if self.state.g_lat.abs() >= 0.85 && self.last_brake <= 0.30 && self.last_steer.abs() >= 0.12 {
                let front_slip = (pkt.wheel_slip[2].abs() + pkt.wheel_slip[3].abs()) * 0.5;
                let rear_slip = (pkt.wheel_slip[0].abs() + pkt.wheel_slip[1].abs()) * 0.5;
                let front_surf = (self.state.tyres_surface_temp[2] as f32 + self.state.tyres_surface_temp[3] as f32) * 0.5;
                let rear_surf = (self.state.tyres_surface_temp[0] as f32 + self.state.tyres_surface_temp[1] as f32) * 0.5;
                let raw_bal = ((rear_slip - front_slip) * 145.0 + (rear_surf - front_surf) * 0.65).clamp(-100.0, 100.0);
                if self.state.speed_kmh >= 165 {
                    let alpha = if self.aero_hs_samples < 20 { 0.08 } else { 0.04 };
                    self.aero_hs_ema = if self.aero_hs_samples == 0 {
                        raw_bal
                    } else {
                        self.aero_hs_ema * (1.0 - alpha) + raw_bal * alpha
                    };
                    self.aero_hs_samples = self.aero_hs_samples.saturating_add(1);
                } else {
                    let alpha = if self.aero_ls_samples < 20 { 0.08 } else { 0.04 };
                    self.aero_ls_ema = if self.aero_ls_samples == 0 {
                        raw_bal
                    } else {
                        self.aero_ls_ema * (1.0 - alpha) + raw_bal * alpha
                    };
                    self.aero_ls_samples = self.aero_ls_samples.saturating_add(1);
                }
            }
        }
        self.recompute_aero_verdict();

        // Spatial 3-band proximity spotter
        if self.state.speed_kmh < 40
            || self.state.pit_status != 0
            || (fx * fx + fz * fz) < 0.1
            || (rx * rx + rz * rz) < 0.1
        {
            self.state.spotter_status = "Clear".into();
        } else {
            let mut left_near = false;
            let mut right_near = false;
            // Enter proximity tighter (3.7m) than release (4.6m) to prevent side-by-side flicker spam
            let lat_lim = if self.spotter_state == "clear" { 3.7 } else { 4.6 };
            let (fwd_min, fwd_max) = if self.spotter_state == "clear" { (-5.0, 4.6) } else { (-5.8, 5.4) };
            for i in 0..22u8 {
                if i == p_idx || (!self.active_on_track.is_empty() && !self.active_on_track.contains(&i)) {
                    continue;
                }
                let cm = &pkt.car_motion_data[i as usize];
                let dx = cm.world_position_x - me.world_position_x;
                let dz = cm.world_position_z - me.world_position_z;
                let fwd = dx * fx + dz * fz;
                let lat = dx * rx + dz * rz;
                if (fwd_min..=fwd_max).contains(&fwd) && (1.35..=lat_lim).contains(&lat.abs()) {
                    if lat < 0.0 {
                        left_near = true;
                    } else {
                        right_near = true;
                    }
                }
            }
            let new_state = match (left_near, right_near) {
                (true, true) => "three_wide",
                (true, false) => "left",
                (false, true) => "right",
                (false, false) => "clear",
            };
            self.state.spotter_status = match new_state {
                "three_wide" => "Three Wide!",
                "left" => "Car Left",
                "right" => "Car Right",
                _ => "Clear",
            }
            .into();

            if features.spotter && new_state != self.spotter_state {
                match new_state {
                    "three_wide" => {
                        let msg = match self.bag_pick("spot_3w", 3) {
                            0 => "Three wide! Watch left and right.",
                            1 => "Three wide! Middle of the sandwich, hold straight!",
                            _ => "Cars both sides! Keep it dead straight!",
                        };
                        self.emit(out, "spot_3w", 0, msg.into(), 4.0, now);
                        self.spotter_since = now;
                    }
                    "left" => {
                        let msg = match self.bag_pick("spot_left", 4) {
                            0 => "Car on the left, hold your line.",
                            1 => "On your left.",
                            2 => "Car left, give him room.",
                            _ => "Left side, don't drift.",
                        };
                        self.emit(out, "spot_left", 0, msg.into(), 4.0, now);
                        self.spotter_since = now;
                    }
                    "right" => {
                        let msg = match self.bag_pick("spot_right", 4) {
                            0 => "Car on the right, hold your line.",
                            1 => "On your right.",
                            2 => "Car right, leave a car's width.",
                            _ => "Right side, stay left.",
                        };
                        self.emit(out, "spot_right", 0, msg.into(), 4.0, now);
                        self.spotter_since = now;
                    }
                    "clear" if self.spotter_state != "clear" && now - self.spotter_since >= 0.9 => {
                        let msg = match self.bag_pick("spot_clear", 3) {
                            0 => "All clear.",
                            1 => "You're clear, back to the racing line.",
                            _ => "All clear, push on.",
                        };
                        self.emit(out, "spot_clear", 2, msg.into(), 4.0, now);
                    }
                    _ => {}
                }
                self.spotter_state = new_state.into();
            }
        }

        for row in &mut self.state.leaderboard {
            if let Some(c) = self.cars.get(row.idx as usize) {
                row.world_x = c.world_x;
                row.world_z = c.world_z;
            }
        }
        if !self.state.leaderboard.is_empty() {
            self.leaderboard_ver = self.leaderboard_ver.wrapping_add(1);
        }
    }

    fn handle_session(
        &mut self,
        pkt: PacketSessionData,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) {
        if pkt.track_id != self.last_track_id {
            self.track_slots.clear();
            self.state.track_outline.clear();
            self.state.map_mapped_pct = 0;
            self.map_saved = false;
            self.last_track_id = pkt.track_id;
            self.corners.set_track(pkt.track_id, pkt.track_length);
            self.load_track_map(pkt.track_id, pkt.track_length);
            self.state.corners = self.corners.corners.clone();
            self.outline_ver = self.outline_ver.wrapping_add(1);
            self.corners_ver = self.corners_ver.wrapping_add(1);
        } else {
            self.corners.set_track(pkt.track_id, pkt.track_length);
        }

        self.state.track_id = pkt.track_id;
        self.state.track_name = track_name(pkt.track_id);
        self.state.track_length_m = pkt.track_length;
        self.state.session_type = session_type_name(pkt.session_type).into();
        self.state.is_race_session = matches!(pkt.session_type, 10..=12);
        self.state.total_laps = pkt.total_laps;
        self.state.session_time_left_sec = pkt.session_time_left;
        self.state.session_time_left_fmt = fmt_duration_sec(pkt.session_time_left as f32);
        self.state.game_paused = pkt.game_paused != 0;
        self.state.track_temp_c = pkt.track_temperature;
        self.state.air_temp_c = pkt.air_temperature;
        self.state.weather = weather_name(pkt.weather).into();
        self.state.safety_car = safety_car_name(pkt.safety_car_status).into();
        self.pit_speed_limit = if pkt.pit_speed_limit > 0 { pkt.pit_speed_limit } else { 80 };
        self.state.pit_speed_limit_kmh = self.pit_speed_limit;
        self.raw_weather = pkt.weather;

        let mut yellows = Vec::new();
        for mz in pkt.marshal_zones.iter().take((pkt.num_marshal_zones as usize).min(21)) {
            if mz.zone_flag == 3 {
                yellows.push((mz.zone_start * 1000.0).round() / 1000.0);
            }
        }
        self.state.yellow_zones = yellows.clone();

        if features.track_hazards && !yellows.is_empty() && self.state.track_length_m > 500 && self.state.pit_status == 0 && self.state.speed_kmh > 60 {
            let tl = self.state.track_length_m as f32;
            let my_frac = self.state.lap_distance_m.rem_euclid(tl) / tl;
            for zf in &yellows {
                let mut df = zf - my_frac;
                if df < 0.0 {
                    df += 1.0;
                }
                let dist_ahead = df * tl;
                if (40.0..=650.0).contains(&dist_ahead) {
                    let sec = if *zf < self.state.s2_start_frac { 1 } else if *zf < self.state.s3_start_frac { 2 } else { 3 };
                    self.state.hazard_alert = format!("Yellow Flag {}m ahead (Sector {sec})", dist_ahead as i32);
                    let rounded = ((dist_ahead / 10.0).round() * 10.0) as i32;
                    self.emit(
                        out,
                        "marshal_yellow_ahead",
                        1,
                        format!("Yellow flag {rounded} metres ahead in Sector {sec}. No overtaking, watch for slow cars."),
                        18.0,
                        now,
                    );
                    break;
                }
            }
        } else if yellows.is_empty() && self.state.hazard_alert.starts_with("Yellow Flag") {
            self.state.hazard_alert = "-".into();
        }

        let mut forecast_list: Vec<WeatherForecastItem> = Vec::new();
        let mut rain_eta: Option<(u8, &'static str)> = None;
        for s in pkt.weather_forecast_samples.iter().take((pkt.num_weather_forecast_samples as usize).min(20)) {
            if s.session_type == pkt.session_type || forecast_list.len() < 8 {
                if !forecast_list.iter().any(|x| x.time_offset_min == s.time_offset && x.weather_id == s.weather) {
                    forecast_list.push(WeatherForecastItem {
                        time_offset_min: s.time_offset,
                        weather: weather_name(s.weather).into(),
                        weather_id: s.weather,
                        track_temp_c: s.track_temperature,
                        air_temp_c: s.air_temperature,
                    });
                }
            }
            if rain_eta.is_none() && s.weather >= 3 && s.time_offset > 0 {
                rain_eta = Some((s.time_offset, weather_name(s.weather)));
            }
        }
        forecast_list.truncate(8);
        self.state.weather_forecast = forecast_list;

        if let Some(prev_tt) = self.prev_track_temp_c {
            let drop = prev_tt as i16 - pkt.track_temperature as i16;
            if drop >= 3 && self.state.current_lap >= 1 && features.pit_strategy {
                self.emit(
                    out,
                    "track_temp_drop",
                    3,
                    format!("Track temperature dropped to {} degrees, watch front grip and brake warm-up.", pkt.track_temperature),
                    120.0,
                    now,
                );
                self.prev_track_temp_c = Some(pkt.track_temperature);
            } else if -drop >= 3 && self.state.current_lap >= 1 && features.pit_strategy {
                self.emit_paced(
                    out,
                    "track_temp_spike",
                    3,
                    format!("Sun's out, track temp jumped to {} degrees. Watch for rear thermal deg.", pkt.track_temperature),
                    140.0,
                    3.5,
                    now,
                );
                self.prev_track_temp_c = Some(pkt.track_temperature);
            }
        } else if pkt.track_temperature > 0 {
            self.prev_track_temp_c = Some(pkt.track_temperature);
        }

        // Category K: Dynamic Weather Evolution
        if self.state.current_lap >= 1 && features.pit_strategy && pkt.weather != self.prev_raw_weather {
            let drv_w = self.player_call_name();
            if self.prev_raw_weather <= 2 && pkt.weather == 3 {
                self.was_raining = true;
                let msg = match self.bag_pick("rain_started_drops", 2) {
                    0 => format!("First drops of rain reported on the pit wall, {drv_w}. Grip might start dipping in Sector {}.", self.state.sector),
                    _ => "Light drizzle starting now. Still slicks for the moment, let me know how the grip feels.".into(),
                };
                self.emit_paced(out, "rain_started_drops", 2, msg, 90.0, 3.5, now);
            } else if self.prev_raw_weather <= 3 && pkt.weather >= 4 {
                self.was_raining = true;
                let msg = match self.bag_pick("rain_intensifying", 2) {
                    0 => "Rain is getting heavier, standing water building up. Watch for aquaplaning on the straights.".into(),
                    _ => "Radar shows a heavy cell right over the circuit, conditions worsening fast.".into(),
                };
                self.emit(out, "rain_intensifying", 1, msg, 75.0, now);
            } else if self.prev_raw_weather >= 3 && pkt.weather <= 2 {
                let msg = match self.bag_pick("rain_easing", 2) {
                    0 => "Rain is backing off now, radar looks clear for the next 15 minutes.".into(),
                    _ => format!("Sky's brightening up, {drv_w}. Hold on, a dry line should start forming soon."),
                };
                self.emit_paced(out, "rain_easing", 2, msg, 90.0, 3.5, now);
            }
        }
        self.prev_raw_weather = pkt.weather;

        self.rain_eta_min = rain_eta.map(|r| r.0);
        if let Some((eta, wname)) = rain_eta {
            self.state.rain_forecast = format!("{wname} in ~{eta} min");
            let bucket = if eta <= 5 { 5 } else if eta <= 10 { 10 } else if eta <= 15 { 15 } else { 99 };
            if bucket <= 15 && features.pit_strategy && self.prev_rain_eta_bucket != Some(bucket) {
                self.prev_rain_eta_bucket = Some(bucket);
                self.emit(
                    out,
                    "rain_soon",
                    if bucket <= 5 { 1 } else { 2 },
                    format!("Weather update: {wname} expected in about {eta} minutes. Standby for wet strategy."),
                    75.0,
                    now,
                );
            }
        } else if pkt.weather >= 3 {
            self.prev_rain_eta_bucket = None;
            self.state.rain_forecast = format!("Currently {}", self.state.weather);
            let comp = self.state.tyre_compound.as_str();
            if comp != "-" && !comp.contains("Inter") && !comp.contains("Wet") && features.pit_strategy {
                let target = if pkt.weather >= 4 { "Full Wet" } else { "Intermediate" };
                self.emit(out, "wet_crossover", 1, format!("Track is at crossover! Box this lap for {target} tyres."), 60.0, now);
            }
        } else {
            self.state.rain_forecast = "Dry through forecast window".into();
        }

        if pkt.safety_car_status != self.prev_sc {
            if features.sc_vsc_delta {
                match pkt.safety_car_status {
                    1 => {
                        let msg = if self.state.max_tyre_wear >= 28.0 {
                            format!("Safety Car! Box this lap, box this lap for {}s!", self.state.next_compound_advice)
                        } else {
                            "Safety Car! Stay out, delta positive and save fuel.".into()
                        };
                        self.emit(out, "sc_full", 1, msg, 15.0, now);
                    }
                    2 => {
                        let msg = if self.state.max_tyre_wear >= 32.0 {
                            format!("Virtual Safety Car! Cheap stop open, box this lap for {} tyres.", self.state.next_compound_advice)
                        } else {
                            "Virtual Safety Car! Stay out, keep that VSC delta positive.".into()
                        };
                        self.emit(out, "sc_vsc", 1, msg, 15.0, now);
                    }
                    3 => {
                        self.emit(out, "formation_lap", 2, "Formation lap underway. Warm those tyres, big burnouts, build brake temp smoothly.".into(), 60.0, now);
                    }
                    0 if self.prev_sc == 1 => {
                        let leader = self.cars.iter().find(|c| c.position == 1).map(|c| c.name.clone()).unwrap_or_else(|| "the leader".into());
                        let rival = if self.state.rival_ahead_name != "-" { self.state.rival_ahead_name.clone() } else { leader.clone() };
                        let msg = match self.bag_pick("sc_restart_prep", 3) {
                            0 => format!("Safety Car lights are out! {leader} controls the pace, stay sharp on the throttle, don't get caught sleeping."),
                            1 => format!("Safety Car in this lap! Expect {leader} to back the pack up, warm the fronts and be ready to pounce."),
                            _ => format!("Green flag coming soon, stay right on {rival}'s gearbox for the restart!"),
                        };
                        self.emit(out, "sc_end", 1, msg, 10.0, now);
                    }
                    0 if self.prev_sc == 2 => {
                        let msg = match self.bag_pick("vsc_ending_alert", 2) {
                            0 => "VSC ending! Keep the delta positive until the panel goes green, then full send!".into(),
                            _ => "Virtual Safety Car ending shortly, get ready to pick up the throttle.".into(),
                        };
                        self.emit(out, "vsc_ending_alert", 1, msg, 10.0, now);
                    }
                    _ => {}
                }
            }
            self.prev_sc = pkt.safety_car_status;
        }
        self.recompute_strategy();
    }

    fn handle_participants(&mut self, pkt: PacketParticipantsData, p_idx: u8) {
        if (1..=22).contains(&pkt.num_active_cars) {
            self.state.active_cars_count = pkt.num_active_cars;
        }
        let player_tid = pkt.participants.get(p_idx as usize).map(|p| p.team_id).unwrap_or(255);
        for (i, pt) in pkt.participants.iter().enumerate().take(22) {
            let idx = i as u8;
            let raw = pt.name.trim();
            let resolved = if !raw.is_empty() && raw != "Player" {
                raw.to_string()
            } else {
                let known = driver_name(pt.driver_id);
                if !known.is_empty() {
                    known.to_string()
                } else if !raw.is_empty() {
                    raw.to_string()
                } else {
                    String::new()
                }
            };
            if !resolved.is_empty() {
                self.participants.insert(idx, resolved.clone());
                self.cars[i].name = resolved.clone();
                self.cars[i].code = make_driver_code(&resolved, idx == p_idx);
            }
            let tn = team_name(pt.team_id).to_string();
            self.team_names.insert(idx, tn.clone());
            self.team_ids.insert(idx, pt.team_id);
            self.race_numbers.insert(idx, pt.race_number);
            {
                let car = &mut self.cars[i];
                car.team = tn.clone();
                car.team_id = pt.team_id;
                car.race_number = pt.race_number;
                car.is_teammate = idx != p_idx && pt.team_id == player_tid;
            }
            if idx == p_idx {
                self.state.player_name = self.driver_name_for(idx, self.state.position);
                self.state.player_team = tn;
            }
        }
    }

    fn handle_lap_data(
        &mut self,
        pkt: PacketLapData,
        p_idx: u8,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) -> Option<LapRecord> {
        let Some(me) = pkt.lap_data.get(p_idx as usize) else { return None };

        // Record completed player lap for history log BEFORE overwriting lap state
        let mut completed_lap_rec: Option<LapRecord> = None;
        if me.current_lap_num > self.prev_player_lap_record_lap && self.prev_player_lap_record_lap >= 1 && me.last_lap_time > 10.0 {
            let total_ms = (me.last_lap_time * 1000.0).round() as i64;
            let s1 = self.prev_player_s1_ms;
            let s2 = self.prev_player_s2_ms;
            let s3 = if s1 > 0 && s2 > 0 && total_ms > (s1 as i64 + s2 as i64) {
                (total_ms - s1 as i64 - s2 as i64) as u16
            } else {
                me.best_lap_s3_ms
            };
            if !self.prev_player_lap_invalid && self.cur_lap_trace.len() >= 10 && (me.best_lap_time <= 0.0 || me.last_lap_time <= me.best_lap_time + 0.005) {
                self.best_lap_trace = self.cur_lap_trace.clone();
            }
            self.cur_lap_trace.clear();
            completed_lap_rec = Some(LapRecord {
                timestamp: chrono::Local::now().format("%H:%M:%S").to_string(),
                session_type: self.state.session_type.clone(),
                track_name: self.state.track_name.clone(),
                lap_num: self.prev_player_lap_record_lap,
                position: self.state.position,
                lap_time_sec: me.last_lap_time,
                lap_time_fmt: fmt_lap_time(me.last_lap_time),
                s1_ms: s1,
                s2_ms: s2,
                s3_ms: s3,
                compound: self.state.tyre_compound.clone(),
                max_wear_pct: self.state.max_tyre_wear,
                fuel_in_tank_kg: self.state.fuel_in_tank_kg,
                invalid: self.prev_player_lap_invalid,
            });
        }
        if me.current_lap_num >= 1 {
            self.prev_player_lap_record_lap = me.current_lap_num;
        }
        self.prev_player_lap_invalid = me.current_lap_invalid != 0;
        if me.sector1_ms > 0 {
            self.prev_player_s1_ms = me.sector1_ms;
        }
        if me.sector2_ms > 0 {
            self.prev_player_s2_ms = me.sector2_ms;
        }

        // Player raw timing fields (exact from UDP!)
        self.state.position = me.car_position;
        self.state.grid_position = me.grid_position;
        self.state.current_lap = me.current_lap_num;
        self.state.sector = me.sector + 1;
        self.state.pit_status = me.pit_status;
        self.state.driver_status = driver_status_name(me.driver_status).into();
        self.state.current_lap_time = (me.current_lap_time * 1000.0).round() / 1000.0;
        self.state.current_lap_fmt = fmt_lap_time(self.state.current_lap_time);
        self.state.last_lap_time = (me.last_lap_time * 1000.0).round() / 1000.0;
        self.state.last_lap_fmt = fmt_lap_time(self.state.last_lap_time);
        self.state.best_lap_time = (me.best_lap_time * 1000.0).round() / 1000.0;
        self.state.best_lap_fmt = fmt_lap_time(self.state.best_lap_time);
        self.state.cur_s1_ms = me.sector1_ms;
        self.state.cur_s2_ms = me.sector2_ms;
        self.state.cur_s1_fmt = fmt_sector_ms(me.sector1_ms);
        self.state.cur_s2_fmt = fmt_sector_ms(me.sector2_ms);
        self.state.pb_s1_ms = me.best_lap_s1_ms;
        self.state.pb_s2_ms = me.best_lap_s2_ms;
        self.state.pb_s3_ms = me.best_lap_s3_ms;
        self.state.pb_s1_fmt = fmt_sector_ms(me.best_lap_s1_ms);
        self.state.pb_s2_fmt = fmt_sector_ms(me.best_lap_s2_ms);
        self.state.pb_s3_fmt = fmt_sector_ms(me.best_lap_s3_ms);
        self.state.overall_best_s1_ms = me.best_overall_s1_ms;
        self.state.overall_best_s2_ms = me.best_overall_s2_ms;
        self.state.overall_best_s3_ms = me.best_overall_s3_ms;
        let s1_ref = if me.sector1_ms > 0 { me.sector1_ms } else { me.best_lap_s1_ms };
        let s2_ref = if me.sector2_ms > 0 { me.sector2_ms } else { me.best_lap_s2_ms };
        self.state.s1_status = Self::sector_status_color(s1_ref, me.best_lap_s1_ms, me.best_overall_s1_ms).into();
        self.state.s2_status = Self::sector_status_color(s2_ref, me.best_lap_s2_ms, me.best_overall_s2_ms).into();
        self.state.s3_status = Self::sector_status_color(me.best_lap_s3_ms, me.best_lap_s3_ms, me.best_overall_s3_ms).into();

        // Record distance->lap_time trace for live PCU-8D Delta
        if me.pit_status == 0 && me.lap_distance > 5.0 && me.current_lap_time > 0.2 {
            if self.cur_lap_trace.last().is_some_and(|&(ld, _)| me.lap_distance + 200.0 < ld) {
                self.cur_lap_trace.clear();
            }
            if self.cur_lap_trace.last().is_none_or(|&(ld, _)| me.lap_distance >= ld + 18.0) {
                self.cur_lap_trace.push((me.lap_distance, me.current_lap_time));
            }
        }
        let tl_now = self.state.track_length_m as f32;
        let computed_delta = if me.pit_status == 0 && me.lap_distance > 30.0 && me.current_lap_time > 1.0 && me.best_lap_time > 15.0 {
            if let Some(ref_t) = Self::interpolate_trace_time(&self.best_lap_trace, me.lap_distance) {
                Some(((me.current_lap_time - ref_t) * 1000.0).round() / 1000.0)
            } else if tl_now > 500.0 && matches!(me.driver_status, 1 | 4) {
                let expected = (me.lap_distance.clamp(0.0, tl_now) / tl_now) * me.best_lap_time;
                Some((((me.current_lap_time - expected).clamp(-9.9, 9.9)) * 1000.0).round() / 1000.0)
            } else {
                None
            }
        } else {
            None
        };
        self.state.live_delta_sec = computed_delta;
        self.state.predicted_lap_fmt = if let (Some(d), true) = (computed_delta, me.best_lap_time > 15.0) {
            fmt_lap_time((me.best_lap_time + d).max(15.0))
        } else if me.best_lap_time > 15.0 {
            self.state.best_lap_fmt.clone()
        } else {
            "-".into()
        };

        self.state.lap_distance_m = (me.lap_distance * 10.0).round() / 10.0;
        self.state.lap_invalid = me.current_lap_invalid != 0;
        self.state.penalties_sec = me.penalties;
        self.state.safety_car_delta_sec = (me.safety_car_delta * 100.0).round() / 100.0;
        self.update_sector_analysis();

        // Corner telemetry calibration + next-corner guidance
        let corners_changed = self.corners.observe_player(
            me.pit_status,
            self.state.off_track,
            self.state.lap_invalid,
            me.lap_distance,
            self.session_time_s,
            self.state.speed_kmh,
            self.last_throttle,
            self.last_brake,
            self.last_steer,
            self.state.gear,
            me.sector + 1,
            self.state.world_x,
            self.state.world_z,
        );
        self.last_player_sector = me.sector + 1;
        let (next_c, call_c) = self.corners.next_corner_and_callout(
            me.lap_distance,
            self.state.speed_kmh,
            me.pit_status,
            features.corner_lead_m,
            now,
        );
        self.state.next_corner = next_c;
        if corners_changed || self.state.corners.len() != self.corners.corners.len() {
            self.state.corners = self.corners.corners.clone();
            self.corners_ver = self.corners_ver.wrapping_add(1);
        }
        if features.corner_callouts {
            if let Some((cid, cmsg)) = call_c {
                self.emit(out, &format!("corner_{cid}"), 2, cmsg, 12.0, now);
            }
        }

        if features.sc_vsc_delta && matches!(self.state.safety_car.as_str(), "Virtual Safety Car" | "Safety Car") && self.state.safety_car_delta_sec < -0.25 && self.state.pit_status == 0 {
            self.emit(
                out,
                "vsc_delta_neg",
                1,
                format!("Watch the {} delta, you are {:.1} seconds negative! Slow down now to avoid a penalty.", self.state.safety_car, self.state.safety_car_delta_sec.abs()),
                8.0,
                now,
            );
        }

        // Complete Sector 1 / Sector 2 & Live PB Delta callouts (Race + Quali + Practice)
        if features.position_race_updates && me.pit_status == 0 {
            if me.sector1_ms > 0 && me.sector1_ms != self.prev_s1_ms_seen {
                self.prev_s1_ms_seen = me.sector1_ms;
                let d_name = self.player_call_name();
                if me.best_overall_s1_ms > 0 && me.sector1_ms <= me.best_overall_s1_ms {
                    self.consecutive_purple_s1 = true;
                    let msg = match self.bag_pick("purple_s1", 3) {
                        0 => format!("Purple sector one, {d_name}! Fastest overall through Sector 1!"),
                        1 => format!("Fastest Sector 1 of the session, {d_name}! Keep it nailed together."),
                        _ => "Lighting up the timing screens, purple Sector 1! Don't overdrive the rest of the lap.".into(),
                    };
                    self.emit(out, "purple_s1_live", 2, msg, 35.0, now);
                } else {
                    self.consecutive_purple_s1 = false;
                    let ref_s1 = if me.best_lap_s1_ms > 0 { me.best_lap_s1_ms } else { me.best_overall_s1_ms };
                    if ref_s1 > 0 && me.sector1_ms > ref_s1 + 260 && self.state.safety_car == "Normal" && self.state.current_lap >= 2 {
                        let tenths = ((me.sector1_ms - ref_s1) as f32 / 100.0).round() as i32;
                        if (3..=9).contains(&tenths) {
                            self.emit(out, "sector1_delta_warn", 3, format!("{tenths} tenths off in Sector 1, {d_name}. Brake cleaner into Sector 2."), 50.0, now);
                        }
                    }
                }
            }
            if me.sector2_ms > 0 && me.sector2_ms != self.prev_s2_ms_seen {
                self.prev_s2_ms_seen = me.sector2_ms;
                let d_name = self.player_call_name();
                if me.best_overall_s2_ms > 0 && me.sector2_ms <= me.best_overall_s2_ms {
                    let msg = if self.consecutive_purple_s1 {
                        format!("Another purple in sector two! Mega, {d_name}, keep it hooked up!")
                    } else if self.bag_pick("purple_s2", 2) == 0 {
                        format!("Purple sector two, {d_name}! Keep it hooked up through the final sector!")
                    } else {
                        "Purple in Sector 2! You're on a flyer, bring it home through the final corners!".into()
                    };
                    self.emit(out, "purple_s2_live", 2, msg, 35.0, now);
                } else if !self.state.is_race_session && computed_delta.is_some_and(|d| d <= -0.35) {
                    let tenths = (computed_delta.unwrap().abs() * 10.0).max(1.0);
                    self.emit(out, "quali_green_delta", 3, format!("Strong lap {d_name}, {tenths:.0} tenths up on your personal best into Sector 3!"), 40.0, now);
                } else if me.best_overall_s2_ms > 0 && me.sector2_ms > me.best_overall_s2_ms + 180 && self.state.safety_car == "Normal" {
                    let tenths = ((me.sector2_ms - me.best_overall_s2_ms) as f32 / 100.0).round() as i32;
                    if (2..=6).contains(&tenths) {
                        self.emit(out, "sector_delta_warn", 3, format!("{tenths} tenths down in sector two, {d_name}. Focus on exit traction."), 50.0, now);
                    }
                }
            }
        }

        let ref_lap = if self.state.best_lap_time > 25.0 { self.state.best_lap_time } else { self.state.last_lap_time };
        if ref_lap > 25.0 && self.state.track_length_m > 1000 {
            self.ref_lap_speed_ms = self.state.track_length_m as f32 / ref_lap;
        }

        let mut active_set = HashSet::new();
        let mut ranked_indices: Vec<usize> = Vec::new();
        let mut leader_idx: Option<usize> = None;
        let mut ahead_idx: Option<usize> = None;
        let mut behind_idx: Option<usize> = None;
        let tl = self.state.track_length_m as f32;

        let cars_in_pit_codes: Vec<String> = pkt
            .lap_data
            .iter()
            .enumerate()
            .take(22)
            .filter(|&(ci, ld)| ci as u8 != p_idx && ld.car_position > 0 && matches!(ld.pit_status, 1 | 2))
            .map(|(ci, ld)| {
                let nm = self.driver_name_for(ci as u8, ld.car_position);
                make_driver_code(&nm, false)
            })
            .collect();
        let ahead_pitting_count = pkt
            .lap_data
            .iter()
            .enumerate()
            .take(22)
            .filter(|&(ci, ld)| {
                ci as u8 != p_idx
                    && ld.car_position > 0
                    && ld.car_position < me.car_position
                    && matches!(ld.pit_status, 1 | 2)
            })
            .count();

        for (i, ld) in pkt.lap_data.iter().enumerate().take(22) {
            let idx = i as u8;
            let pos = ld.car_position;
            if pos == 0 {
                continue;
            }
            ranked_indices.push(i);
            let new_sec = ld.sector + 1;
            if let Some(&old_sec) = self.prev_car_sector.get(&idx) {
                if tl > 500.0 && ld.pit_status == 0 && ld.lap_distance > 50.0 {
                    let frac = (ld.lap_distance.rem_euclid(tl)) / tl;
                    if old_sec == 1 && new_sec == 2 && (0.15..=0.55).contains(&frac) {
                        self.state.s2_start_frac = (frac * 1000.0).round() / 1000.0;
                    } else if old_sec == 2 && new_sec == 3 && (0.45..=0.88).contains(&frac) {
                        self.state.s3_start_frac = (frac * 1000.0).round() / 1000.0;
                    }
                }
            }
            self.prev_car_sector.insert(idx, new_sec);

            let prev_pit = self.prev_car_pit.get(&idx).copied().unwrap_or(ld.pit_status);
            if prev_pit == 0 && matches!(ld.pit_status, 1 | 2) && ld.current_lap_num >= 1 {
                let cnt = self.pit_counts.entry(idx).or_insert(0);
                *cnt += 1;
                if features.rival_pit_penalties && idx != p_idx && self.state.is_race_session && self.state.current_lap >= 2 {
                    let nm = self.driver_name_for(idx, pos);
                    let gap_p = self.cars[i].gap_to_player_sec;
                    if pos + 1 == self.state.position {
                        let drv = self.player_call_name();
                        let msg = match self.bag_pick("overcut_push", 3) {
                            0 => format!("Push now! {nm} ahead in P{pos} has boxed, critical in-lap for the overcut."),
                            1 => format!("{nm} just boxed! It's Hammer Time, {drv}, push every single tenth to make the overcut work!"),
                            _ => format!("Opposite to {nm}, stay out and push! Give me qualifying pace right now."),
                        };
                        self.emit(out, "rival_pitted_overcut", 2, msg, 25.0, now);
                    } else if pos == self.state.position + 1 && gap_p.is_some_and(|g| (0.0..=4.0).contains(&g)) {
                        self.emit(out, "rival_undercut_threat", 1, format!("Undercut threat! {nm} behind in P{pos} has boxed, push hard this lap to cover."), 25.0, now);
                    } else if self.cars[i].is_teammate {
                        if self.state.est_tyre_laps_left.is_some_and(|l| l <= 2.5) {
                            self.emit_paced(
                                out,
                                "double_stack_warning",
                                2,
                                "Heads up, we might have to double-stack with your teammate. Give a three-second gap into the final sector if you can.".into(),
                                45.0,
                                3.5,
                                now,
                            );
                        } else {
                            self.emit(out, &format!("pit_team_{idx}"), 3, format!("Team update: {nm} in P{pos} has entered the pit lane."), 35.0, now);
                        }
                    } else if cars_in_pit_codes.len() >= 2 && ahead_pitting_count >= 2 {
                        let drv = self.player_call_name();
                        let list = cars_in_pit_codes.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
                        self.emit(out, "cars_ahead_pitting", 2, format!("Cars ahead are pitting, {drv}! Pit lane: {list}. Push now!"), 25.0, now);
                    } else if cars_in_pit_codes.len() >= 2 {
                        let list = cars_in_pit_codes.iter().take(4).cloned().collect::<Vec<_>>().join(", ");
                        self.emit(out, "pit_lane_summary", 3, format!("Pit lane: {list}."), 28.0, now);
                    } else if (pos as i16 - self.state.position as i16).abs() <= 3 || pos <= 3 {
                        self.emit(out, "pit_rival_global", 3, format!("Pit update: {nm} in P{pos} has entered the pit lane."), 25.0, now);
                    } else {
                        self.emit(out, "pit_field_entry", 3, format!("Track update: {nm} in P{pos} is into the pits."), 45.0, now);
                    }
                }
            } else if matches!(prev_pit, 1 | 2) && ld.pit_status == 0 && ld.current_lap_num >= 1 {
                if features.rival_pit_penalties && idx != p_idx && self.state.is_race_session && self.state.current_lap >= 2 {
                    let nm = self.driver_name_for(idx, pos);
                    let tyre = if self.cars[i].tyre_compound != "-" {
                        self.cars[i].tyre_compound.clone()
                    } else {
                        "fresh".into()
                    };
                    let spd_ref = self.ref_lap_speed_ms.max(40.0);
                    let diff_s = (ld.total_distance - me.total_distance) / spd_ref;
                    if pos < me.car_position && (0.0..=3.2).contains(&diff_s) {
                        self.emit(out, &format!("pit_exit_{idx}"), 2, format!("{nm} is out just ahead in P{pos} on {tyre} tyres."), 25.0, now);
                    } else if pos > me.car_position && (-3.5..0.0).contains(&diff_s) {
                        self.emit(out, &format!("pit_exit_{idx}"), 2, format!("{nm} is out on {tyre} tyres, you're ahead of him in P{}.", me.car_position), 25.0, now);
                    } else if (pos as i16 - me.car_position as i16).abs() <= 3 || pos <= 3 || self.cars[i].is_teammate {
                        self.emit(out, "pit_exit_ambient", 3, format!("{nm} rejoins in P{pos} on {tyre} tyres."), 30.0, now);
                    }
                }
            }
            self.prev_car_pit.insert(idx, ld.pit_status);

            let prev_cpos = self.prev_car_pos.insert(idx, pos).unwrap_or(pos);
            if features.position_race_updates
                && idx != p_idx
                && self.state.is_race_session
                && self.state.current_lap >= 2
                && me.pit_status == 0
                && prev_pit == 0
                && ld.pit_status == 0
                && pos > 0
                && prev_cpos > 0
                && pos < prev_cpos
                && pos != me.car_position
                && ((pos as i16 - me.car_position as i16).abs() <= 3 || pos <= 3 || self.cars[i].is_teammate)
            {
                let winner = self.driver_name_for(idx, pos);
                let loser = pkt
                    .lap_data
                    .iter()
                    .enumerate()
                    .take(22)
                    .find(|&(oi, old)| oi != i && oi as u8 != p_idx && old.car_position == pos + 1 && old.pit_status == 0)
                    .map(|(oi, old)| self.driver_name_for(oi as u8, old.car_position));
                let msg = if self.cars[i].is_teammate {
                    match loser {
                        Some(l) => format!("Teammate {winner} passes {l} for P{pos}."),
                        None => format!("Teammate {winner} is up to P{pos}."),
                    }
                } else {
                    match loser {
                        Some(l) => format!("Position change: {winner} passes {l} for P{pos}."),
                        None => format!("Position change: {winner} moves up to P{pos}."),
                    }
                };
                self.emit(out, "field_pos_change", 3, msg, 24.0, now);
            }

            let res_str = result_status_name(ld.result_status).to_string();
            if matches!(ld.result_status, 2 | 3) {
                active_set.insert(idx);
            }

            let nm = self.driver_name_for(idx, pos);
            let car = &mut self.cars[i];
            car.is_player = idx == p_idx;
            car.name = nm.clone();
            car.code = make_driver_code(&nm, idx == p_idx);
            car.position = pos;
            car.grid_position = ld.grid_position;
            car.pos_gain = if ld.grid_position > 0 { ld.grid_position as i16 - pos as i16 } else { 0 };
            car.current_lap = ld.current_lap_num;
            car.sector = new_sec;
            car.driver_status = driver_status_name(ld.driver_status).into();
            car.pit_status = ld.pit_status;
            car.pit_stops = *self.pit_counts.get(&idx).unwrap_or(&0);
            car.result_status = res_str;
            car.penalties_sec = ld.penalties;
            car.lap_invalid = ld.current_lap_invalid != 0;
            car.lap_distance_m = ld.lap_distance;
            car.total_distance_m = ld.total_distance;
            car.last_lap_time = ld.last_lap_time;
            car.best_lap_time = ld.best_lap_time;
            car.last_lap_fmt = fmt_lap_time(ld.last_lap_time);
            car.best_lap_fmt = fmt_lap_time(ld.best_lap_time);
            car.cur_s1_ms = ld.sector1_ms;
            car.cur_s2_ms = ld.sector2_ms;
            car.best_s1_ms = ld.best_lap_s1_ms;
            car.best_s2_ms = ld.best_lap_s2_ms;
            car.best_s3_ms = ld.best_lap_s3_ms;
            let disp_s1 = if ld.sector1_ms > 0 { ld.sector1_ms } else { ld.best_lap_s1_ms };
            let disp_s2 = if ld.sector2_ms > 0 { ld.sector2_ms } else { ld.best_lap_s2_ms };
            car.s1_fmt = fmt_sector_ms(disp_s1);
            car.s2_fmt = fmt_sector_ms(disp_s2);
            car.s3_fmt = fmt_sector_ms(ld.best_lap_s3_ms);

            let prev_d = self.prev_car_lap_dist.insert(idx, ld.lap_distance).unwrap_or(ld.lap_distance);
            if ld.lap_distance + 500.0 < prev_d {
                if let Some(t) = self.dist_trace.get_mut(&idx) {
                    t.clear();
                }
            }
            let trace = self.dist_trace.entry(idx).or_insert_with(|| VecDeque::with_capacity(260));
            if trace.back().is_none_or(|&(last_d, _)| ld.lap_distance > last_d + 4.0) {
                if trace.len() >= 260 {
                    trace.pop_front();
                }
                trace.push_back((ld.lap_distance, self.session_time_s));
            }

            if pos == 1 {
                leader_idx = Some(i);
            }
            if me.car_position > 1 && pos == me.car_position - 1 {
                ahead_idx = Some(i);
            }
            if me.car_position > 0 && pos == me.car_position + 1 {
                behind_idx = Some(i);
            }
        }
        self.active_on_track = active_set.clone();
        ranked_indices.sort_by_key(|&i| self.cars[i].position);

        let player_best = pkt.lap_data[p_idx as usize].best_lap_time;
        let leader_best = leader_idx.map(|l| pkt.lap_data[l].best_lap_time).unwrap_or(0.0);
        let leader_td = leader_idx.map(|l| pkt.lap_data[l].total_distance).unwrap_or(0.0);
        let player_td = pkt.lap_data[p_idx as usize].total_distance;

        if !self.state.is_race_session {
            for k in 0..ranked_indices.len() {
                let ci = ranked_indices[k];
                let car_best = pkt.lap_data[ci].best_lap_time;
                if leader_best > 15.0 && car_best > 15.0 {
                    self.cars[ci].gap_to_leader_sec = Some(((car_best - leader_best) * 1000.0).round() / 1000.0);
                } else {
                    self.cars[ci].gap_to_leader_sec = None;
                }
                self.cars[ci].laps_behind_leader = 0;
                self.cars[ci].interval_ahead_sec = if k > 0 {
                    let ab = pkt.lap_data[ranked_indices[k - 1]].best_lap_time;
                    if ab > 15.0 && car_best > 15.0 { Some(((car_best - ab).max(0.0) * 1000.0).round() / 1000.0) } else { None }
                } else {
                    None
                };
                self.cars[ci].gap_to_player_sec = if ci == p_idx as usize {
                    Some(0.0)
                } else if car_best > 15.0 && player_best > 15.0 {
                    Some(((car_best - player_best) * 1000.0).round() / 1000.0)
                } else {
                    None
                };
                self.cars[ci].closing_rate_sps = 0.0;
            }
        } else {
            for k in 0..ranked_indices.len() {
                let ci = ranked_indices[k];
                let my_td = pkt.lap_data[ci].total_distance;
                let laps_down = if leader_idx.is_some() && tl > 500.0 {
                    let ld_lap = pkt.lap_data[leader_idx.unwrap()].current_lap_num as i16;
                    let my_lap = pkt.lap_data[ci].current_lap_num as i16;
                    if ld_lap > my_lap && (leader_td - my_td) >= tl * 0.9 { (ld_lap - my_lap) as u8 } else { 0 }
                } else {
                    0
                };
                self.cars[ci].laps_behind_leader = laps_down;
                self.cars[ci].gap_to_leader_sec = if leader_idx == Some(ci) {
                    Some(0.0)
                } else if leader_idx.is_some() && laps_down == 0 && (leader_td > 1.0 || my_td > 1.0) {
                    Some(self.estimate_time_gap(leader_idx.unwrap() as u8, leader_td, my_td))
                } else {
                    None
                };
                self.cars[ci].interval_ahead_sec = if k > 0 {
                    let ai = ranked_indices[k - 1];
                    let ai_td = pkt.lap_data[ai].total_distance;
                    if ai_td > 1.0 || my_td > 1.0 {
                        Some(self.estimate_time_gap(ai as u8, ai_td, my_td))
                    } else {
                        None
                    }
                } else {
                    None
                };

                if ci == p_idx as usize {
                    self.cars[ci].gap_to_player_sec = Some(0.0);
                    self.cars[ci].closing_rate_sps = 0.0;
                } else {
                    let gap_p = if my_td >= player_td {
                        -self.estimate_time_gap(ci as u8, my_td, player_td)
                    } else {
                        self.estimate_time_gap(p_idx, player_td, my_td)
                    };
                    self.cars[ci].gap_to_player_sec = Some(gap_p);
                    if let Some(&(prev_t, prev_g)) = self.prev_gap_sample.get(&(ci as u8)) {
                        let dt = now - prev_t;
                        if dt >= 1.5 {
                            self.cars[ci].closing_rate_sps = (((gap_p - prev_g) / dt as f32) * 100.0).round() / 100.0;
                            self.prev_gap_sample.insert(ci as u8, (now, gap_p));
                        }
                    } else {
                        self.prev_gap_sample.insert(ci as u8, (now, gap_p));
                    }
                }
            }
        }
        self.state.gap_to_leader_sec = self.cars[p_idx as usize].gap_to_leader_sec;
        self.state.drs_train_detected = false;
        if self.state.is_race_session && self.state.position >= 3 {
            if let Some(pos_idx) = ranked_indices.iter().position(|&ci| ci == p_idx as usize) {
                if pos_idx >= 2 {
                    let c1 = &self.cars[ranked_indices[pos_idx - 1]];
                    let c2 = &self.cars[ranked_indices[pos_idx - 2]];
                    let train_chain = if pos_idx >= 3 {
                        c1.interval_ahead_sec.is_some_and(|g| g <= 1.0)
                            && c2.interval_ahead_sec.is_some_and(|g| g <= 1.0)
                    } else {
                        // P3 right behind P2 who is in P1's DRS range is a 3-car DRS train
                        c1.interval_ahead_sec.is_some_and(|g| g <= 1.0)
                    };
                    if train_chain && self.state.gap_ahead_sec.is_some_and(|g| g <= 1.5) {
                        self.state.drs_train_detected = true;
                    }
                }
            }
        }

        // Qualifying traffic check
        let mut q_traffic = "-".to_string();
        if !self.state.is_race_session && tl > 500.0 && self.state.pit_status == 0 && matches!(me.driver_status, 1 | 3 | 4) {
            let mut nearest_m = 9999.0_f32;
            let mut nearest_who = String::new();
            for &idx in &active_set {
                if idx == p_idx {
                    continue;
                }
                let dm = (self.cars[idx as usize].lap_distance_m - self.state.lap_distance_m).rem_euclid(tl);
                if (25.0..=280.0).contains(&dm) && dm < nearest_m {
                    nearest_m = dm;
                    nearest_who = self.cars[idx as usize].name.clone();
                }
            }
            if !nearest_who.is_empty() {
                q_traffic = format!("Traffic {nearest_who} {}m ahead", nearest_m as i32);
                if me.driver_status == 3 && features.track_hazards {
                    self.emit(out, "quali_space", 3, format!("Traffic ahead, {nearest_who} is {} metres ahead. Build a gap before starting your flying lap.", ((nearest_m / 10.0).round() * 10.0) as i32), 35.0, now);
                }
            }
        }
        self.state.quali_traffic_alert = q_traffic;

        // Strict slow-car hazard detector (no FP2 pit-exit false alarms!)
        let mut hazard_found = false;
        let can_check_hazards = features.track_hazards
            && tl > 500.0
            && self.state.pit_status == 0
            && self.state.speed_kmh >= 105
            && self.state.safety_car != "Formation Lap"
            && !(self.state.is_race_session && self.state.current_lap <= 1 && self.state.current_lap_time < 8.0);
        for i in 0..22usize {
            self.cars[i].is_slow_hazard = false;
        }
        if can_check_hazards {
            for &idx in &active_set {
                if idx == p_idx {
                    continue;
                }
                let c = &self.cars[idx as usize];
                if c.pit_status != 0 || matches!(c.driver_status.as_str(), "In Garage" | "Out Lap" | "In Lap") {
                    continue;
                }
                let dm = (c.lap_distance_m - self.state.lap_distance_m).rem_euclid(tl);
                if (18.0..=400.0).contains(&dm) && c.speed_kmh < 42 {
                    let nm = c.name.clone();
                    let spd = c.speed_kmh;
                    self.cars[idx as usize].is_slow_hazard = true;
                    hazard_found = true;
                    self.state.hazard_alert = format!("HAZARD: {nm} slow {}m ahead ({spd} km/h)!", dm as i32);
                    // Global 15s cooldown key prevents spamming 8 cars sequentially!
                    self.emit(
                        out,
                        "slow_car_global",
                        1,
                        format!("Caution ahead! {nm} stopped or going slow {} metres ahead.", ((dm / 10.0).round() * 10.0) as i32),
                        15.0,
                        now,
                    );
                    break;
                }
            }
        }
        if !hazard_found && self.state.hazard_alert.starts_with("HAZARD:") {
            self.state.hazard_alert = "-".into();
        }

        // Ahead & Behind rivals
        let prev_ahead = self.prev_ahead_idx;
        if let Some(ai) = ahead_idx {
            let ac_gap = self.cars[ai].gap_to_player_sec.map(f32::abs);
            let ac_closing = self.cars[ai].closing_rate_sps;
            let ac_name = self.cars[ai].name.clone();
            let ac_tyre_comp = self.cars[ai].tyre_compound.clone();
            let ac_tyre_age = self.cars[ai].tyre_age;
            let ac_penalties = self.cars[ai].penalties_sec;
            let ac_pit = self.cars[ai].pit_status;
            self.state.gap_ahead_sec = ac_gap;
            self.state.closing_ahead_sps = ac_closing;
            self.state.rival_ahead_name = ac_name.clone();
            self.state.rival_ahead_tyre = format!("{ac_tyre_comp} ({ac_tyre_age}L)");
            self.state.rival_ahead_penalties = ac_penalties;
            if features.position_race_updates
                && self.state.is_race_session
                && self.state.current_lap >= 2
                && self.state.pit_status == 0
                && prev_ahead.is_some_and(|pa| pa != ai as u8)
                && self.state.position == self.prev_pos
                && ac_pit == 0
            {
                let gap_txt = self.state.gap_ahead_sec.map(|g| format!(" at {g:.1} seconds")).unwrap_or_default();
                self.emit(out, "rival_ahead_changed", 3, format!("{ac_name} is now the car ahead{gap_txt} on {ac_tyre_comp} tyres."), 35.0, now);
            }
            self.prev_ahead_idx = Some(ai as u8);
            self.prev_ahead_name = ac_name;
        } else {
            if features.position_race_updates
                && self.state.is_race_session
                && self.state.current_lap >= 2
                && self.state.pit_status == 0
                && prev_ahead.is_some()
                && self.state.position == 1
            {
                let drv_c = self.player_call_name();
                self.emit(out, "clear_air_lead", 3, format!("You've got clear air in front, {drv_c}. Use it!"), 60.0, now);
            }
            self.state.gap_ahead_sec = None;
            self.state.rival_ahead_name = "-".into();
            self.state.rival_ahead_tyre = "-".into();
            self.state.rival_ahead_penalties = 0;
        }
        if let Some(bi) = behind_idx {
            let bc = &self.cars[bi];
            self.state.gap_behind_sec = bc.gap_to_player_sec.map(f32::abs);
            self.state.closing_behind_sps = bc.closing_rate_sps;
            self.state.rival_behind_name = bc.name.clone();
            self.state.rival_behind_tyre = format!("{} ({}L)", bc.tyre_compound, bc.tyre_age);
            self.state.rival_behind_penalties = bc.penalties_sec;
        } else {
            self.state.gap_behind_sec = None;
            self.state.rival_behind_name = "-".into();
            self.state.rival_behind_tyre = "-".into();
            self.state.rival_behind_penalties = 0;
        }

        let drv = self.player_call_name();

        // Race start opening push encouragement (once per race)
        if self.state.is_race_session
            && self.state.current_lap == 1
            && (12.0..=450.0).contains(&self.state.lap_distance_m)
            && self.state.speed_kmh >= 85
            && self.state.pit_status == 0
            && self.state.safety_car == "Normal"
        {
            let msg = match self.bag_pick("race_start_push", 4) {
                0 => format!("And we are racing, {drv}! Watch the cold brakes into Turn 1, keep your nose clean."),
                1 => "Go, go, go! Clean line into the first corner, don't get squeezed on the inside.".into(),
                2 => format!("Away we go, {drv}! Survive Lap 1, you can't win the race at Turn 1."),
                _ => "Lights out! Eyes wide open, watch for late lunges on the inside.".into(),
            };
            self.emit(out, "race_start_push", 2, msg, 1200.0, now);
        }

        // Wrong way / Stationary on track / Rejoin traffic (Category H)
        if self.state.pit_status == 0 && self.state.current_lap >= 1 && tl > 500.0 {
            let d_diff = self.prev_player_lap_dist - me.lap_distance;
            if self.prev_player_lap_dist > 20.0 && me.lap_distance > 20.0 && self.state.speed_kmh >= 18 && d_diff > 8.0 && d_diff < tl * 0.45 && features.track_hazards {
                let since = *self.wrong_way_since.get_or_insert(now);
                if now - since >= 0.45 {
                    let msg = match self.bag_pick("wrong_way_warn", 2) {
                        0 => "Wrong way! Turn the car around safely, watch for oncoming cars!".into(),
                        _ => format!("Facing the wrong way, {drv}. Wait for a clear gap and spin it back round."),
                    };
                    self.emit(out, "wrong_way_warn", 0, msg, 15.0, now);
                }
            } else {
                self.wrong_way_since = None;
            }
            self.prev_player_lap_dist = me.lap_distance;

            if self.state.speed_kmh <= 8 && me.lap_distance >= 120.0 && matches!(me.driver_status, 1 | 4) && self.state.safety_car == "Normal" && features.track_hazards {
                let since = *self.stationary_since.get_or_insert(now);
                if now - since >= 2.2 {
                    let msg = match self.bag_pick("car_stationary_track", 2) {
                        0 => format!("You're stopped on track, {drv}. Watch incoming traffic and get moving as soon as it's safe."),
                        _ => "Keep the car predictable, traffic approaching fast behind you.".into(),
                    };
                    self.emit(out, "car_stationary_track", 1, msg, 18.0, now);
                }
            } else {
                self.stationary_since = None;
            }

            if self.state.off_track || (self.state.speed_kmh < 45 && me.lap_distance >= 120.0) {
                self.was_off_or_slow_rejoin = true;
                if self.state.gap_behind_sec.is_some_and(|g| g <= 2.5) && self.state.rival_behind_name != "-" && features.track_hazards {
                    self.emit_paced(
                        out,
                        "rejoin_traffic_hold",
                        1,
                        format!("Hold on the rejoin, {} coming through at full speed. Let him pass first.", self.state.rival_behind_name),
                        12.0,
                        3.0,
                        now,
                    );
                }
            } else if self.was_off_or_slow_rejoin && self.state.speed_kmh >= 65 && self.state.gap_behind_sec.is_none_or(|g| g > 3.5) {
                self.was_off_or_slow_rejoin = false;
                if features.track_hazards {
                    self.emit_paced(out, "rejoin_traffic_clear", 2, "Clear behind now, safe to rejoin the racing line.".into(), 12.0, 3.0, now);
                }
            }
        }

        // Overtake & Position events with authentic F1 appreciation (Shuffle-Bag, all personal with {drv})
        if self.state.is_race_session && self.state.position > 0 && self.prev_pos > 0 && self.state.pit_status == 0 && self.prev_pit_status == 0 {
            if self.state.position < self.prev_pos {
                let pitted = self.prev_ahead_idx.is_some_and(|i| pkt.lap_data[i as usize].pit_status > 0);
                let pos_now = self.state.position;
                let who = self.prev_ahead_name.clone();
                let msg = if pitted {
                    format!("{who} boxed, up to P{pos_now}. Clean pace, {drv}, push in this free air!")
                } else if pos_now == 1 {
                    format!("Get in there, {drv}! P1! Brilliant overtake on {who}, you lead the race, control the pace now!")
                } else if pos_now <= 3 && self.prev_pos > 3 {
                    format!("Lovely move on {who}, {drv}! Up to P{pos_now}, into the podium places, mega job!")
                } else if pos_now <= 10 && self.prev_pos > 10 {
                    format!("Lovely move on {who}, {drv}! P{pos_now}, into the points now, keep pushing!")
                } else {
                    match self.bag_pick("overtake_done", 6) {
                        0 => format!("Smooth operator, {drv}! Up to P{pos_now}, lovely stuff!"),
                        1 => format!("Sent it down the inside and made it stick, {drv}! P{pos_now} now, break his tow."),
                        2 => format!("Clinical move on {who}, {drv}. Now get your head down and pull away."),
                        3 => format!("That's how you do it, {drv}! Past {who} into P{pos_now}, great braking."),
                        4 => format!("Mega lunge, {drv}! P{pos_now} is yours, now defend the next DRS zone."),
                        _ => format!("Text-book overtake on {who}, {drv}. Clean and decisive, keep that momentum rolling."),
                    }
                };
                self.emit(out, if pitted { "pos_pit_gain" } else { "overtake_done" }, 2, msg, 12.0, now);
            } else if self.state.position > self.prev_pos {
                let who = ahead_idx.map(|i| self.cars[i].name.clone()).unwrap_or_else(|| "rival".into());
                let sec = self.state.sector.clamp(1, 3);
                let msg = match self.bag_pick("overtaken", 4) {
                    0 => format!("Lost the spot to {who}, {drv}. Don't overdrive, stay in his DRS and plan the counter."),
                    1 => format!("{who} got through. Keep it calm, save a bit of battery and strike back."),
                    2 => format!("He had the run on you there, {drv}. Sit in the slipstream and make him burn his tyres."),
                    _ => format!("No worries on {who}, stick with him. Our pace is stronger in Sector {sec}."),
                };
                self.emit(out, "overtaken", 2, msg, 12.0, now);
            }
        }
        if self.state.position > 0 {
            self.prev_pos = self.state.position;
        }

        if self.state.pit_status == 1 && self.prev_pit_status == 0 && features.pit_strategy {
            self.player_pit_enter_at = Some(now);
            self.player_pit_enter_wing_dmg = self.state.front_left_wing_dmg.max(self.state.front_right_wing_dmg);
            let next_comp = if self.state.next_compound_advice != "-" { self.state.next_compound_advice.clone() } else { "fresh".into() };
            let rejoin_note = if self.state.pit_rejoin_advice != "-" { format!(" {}", self.state.pit_rejoin_advice) } else { String::new() };
            self.emit(out, "pit_enter", 2, format!("Box confirmed, {drv}. Pit limiter on at {} kilometres per hour. {next_comp} tyres ready.{rejoin_note}", self.pit_speed_limit), 15.0, now);
        } else if matches!(self.prev_pit_status, 1 | 2) && self.state.pit_status == 0 && self.state.is_race_session && self.state.current_lap >= 1 && features.pit_strategy {
            let tyre = if self.state.tyre_compound != "-" { self.state.tyre_compound.clone() } else { "fresh".into() };
            let stop_dur = self.player_pit_enter_at.take().map(|t0| now - t0);
            let had_wing = self.player_pit_enter_wing_dmg >= 15;
            self.player_pit_enter_wing_dmg = 0;
            let gap_note = self.state.gap_ahead_sec.map(|g| format!(" Car ahead at {g:.1} seconds.")).unwrap_or_default();
            let rival = if self.state.rival_ahead_name != "-" { self.state.rival_ahead_name.clone() } else { "the car ahead".into() };
            let msg = if stop_dur.is_some_and(|d| d > 27.5) && !had_wing {
                match self.bag_pick("pit_exit_slow", 2) {
                    0 => format!("Sorry about the slow stop, {drv}, sticky wheel nut. Head down, we'll make it back on track.{gap_note}"),
                    _ => format!("Bit of a delay in the box, apologies mate. Fresh {tyre}s on, let's recover the time.{gap_note}"),
                }
            } else {
                match self.bag_pick("pit_exit_fast", 3) {
                    0 => format!("Lightning stop from the boys! Out in P{} on fresh {tyre}s, remember cold tyres for two corners.{gap_note}", self.state.position),
                    1 => format!("Mega pit stop, {drv}! P{} on {tyre}s, push out of the pit exit, {rival} is close!", self.state.position),
                    _ => format!("Clean release, P{}. Build temp into the fronts smoothly, then unleash the pace.{gap_note}", self.state.position),
                }
            };
            self.emit(out, "pit_exit_player", 2, msg, 15.0, now);
        }
        self.prev_pit_status = self.state.pit_status;

        // Live Race Battles: Stateful Once-Per-Rival Overtake Decisions (No "overtake overtake" spam!) + Defending + DRS Break Morale
        if self.state.is_race_session && self.state.current_lap >= 2 && self.state.pit_status == 0 {
            let cur_ahead_u8 = ahead_idx.map(|i| i as u8);
            if cur_ahead_u8 != self.advised_overtake_rival {
                self.advised_overtake_rival = cur_ahead_u8;
                self.advised_overtake_kind.clear();
                self.advised_overtake_at = 0.0;
            }
            if let Some(gap_a) = self.state.gap_ahead_sec {
                // Re-arm battle advice cleanly only if player fell well outside the battle (> 3.0s)
                if gap_a > 3.0 && matches!(self.advised_overtake_kind.as_str(), "attack" | "closing") {
                    self.advised_overtake_kind.clear();
                }
                let who = self.state.rival_ahead_name.clone();
                let target_pos = self.state.position.saturating_sub(1).max(1);
                let yellow_active = self.prev_flag == 3 || self.state.hazard_alert.starts_with("Yellow Flag");
                let wing_dmg_max = self.state.front_left_wing_dmg.max(self.state.front_right_wing_dmg);

                let battle_candidate: Option<(&str, &str, u8, String, f64)> = if gap_a <= 1.5 && self.state.safety_car != "Normal" && features.pit_strategy {
                    let sc = self.state.safety_car.clone();
                    Some(("hold_sc", "overtake_hold_sc", 1, format!("Hold station under the {sc}, {drv}. Strictly no overtaking {who}, keep delta positive."), 90.0))
                } else if gap_a <= 1.5 && yellow_active && features.pit_strategy {
                    Some(("hold_yellow", "overtake_hold_yellow", 1, format!("Hold position {drv}, yellow flags ahead! Do not overtake {who} until green track."), 90.0))
                } else if gap_a <= 1.4 && (self.state.puncture_detected || wing_dmg_max >= 30 || self.state.max_tyre_wear >= 68.0) && features.pit_strategy {
                    Some(("hold_damage", "overtake_hold_damage", 2, format!("Negative on the lunge on {who}, {drv}. Look after the car and hold station until our pit stop."), 120.0))
                } else if self.state.safety_car == "Normal" && gap_a <= 1.1 && self.state.fuel_remaining_laps < -0.35 && features.pit_strategy {
                    Some(("hold_fuel", "overtake_hold_fuel", 2, format!("Hold position behind {who} and lift and coast, {drv}, fuel is minus {:.1} laps. Only pass under clean DRS.", self.state.fuel_remaining_laps.abs()), 120.0))
                } else if self.state.safety_car == "Normal" && gap_a <= 1.0 && self.state.tyre_age_laps <= 1 && self.avg_tyre_inner_c > 0.0 && self.avg_tyre_inner_c < 76.0 && features.pit_strategy {
                    Some(("hold_cold", "overtake_hold_cold", 2, format!("Patience on {who}, {drv}. Cold grip on these fresh tyres, wait one sector for temperature before overtaking."), 120.0))
                } else if self.state.safety_car == "Normal" && gap_a <= 1.0 && self.state.current_lap >= 3 && self.state.speed_kmh >= 110 && features.pit_strategy {
                    let ahead_age = ahead_idx.map(|i| self.cars[i].tyre_age).unwrap_or(0);
                    let ahead_tyre = ahead_idx.map(|i| self.cars[i].tyre_compound.clone()).unwrap_or_default();
                    let msg = if (self.state.drs_allowed || self.state.drs_active) && ahead_age >= self.state.tyre_age_laps + 5 && !ahead_tyre.is_empty() && ahead_tyre != "-" {
                        format!("Green light to attack {who}, {drv}! Fresh grip advantage over his {ahead_age}-lap {ahead_tyre} tyres. DRS enabled, take P{target_pos} cleanly into braking!")
                    } else if (self.state.drs_allowed || self.state.drs_active) && self.state.ers_percent >= 55.0 {
                        format!("Inside one second to {who}, {drv}, DRS available and battery strong at {:.0} percent! Use Overtake and attack into the braking zone!", self.state.ers_percent)
                    } else if self.state.drs_allowed || self.state.drs_active {
                        format!("Inside one second to {who} in front, DRS available! Use Overtake and attack into the braking zone.")
                    } else {
                        format!("Right on {who}'s gearbox, {drv}, gap {gap_a:.1} seconds! Send it cleanly down the inside if he leaves the door open.")
                    };
                    Some(("attack", "drs_attack_ahead", 2, msg, 180.0))
                } else if self.state.safety_car == "Normal" && gap_a <= 2.3 && self.state.closing_ahead_sps >= 0.25 && features.pit_strategy {
                    Some(("closing", "closing_driver_ahead", 2, format!("Great pace {drv}, closing fast on {who} in front, gap down to {gap_a:.1} seconds. Stay in his slipstream."), 120.0))
                } else {
                    None
                };

                if let Some((kind, ev_key, prio, msg, rival_cd)) = battle_candidate {
                    // Never downgrade an already-called attack behind the same car into "closing"
                    let suppressed_downgrade = kind == "closing" && self.advised_overtake_kind == "attack";
                    let same_kind = self.advised_overtake_kind == kind;
                    let can_speak = !suppressed_downgrade && (!same_kind || (now - self.advised_overtake_at >= rival_cd));
                    if can_speak {
                        let prev_len = out.len();
                        self.emit(out, ev_key, prio, msg, 12.0, now);
                        if out.len() > prev_len {
                            self.advised_overtake_kind = kind.into();
                            self.advised_overtake_at = now;
                        }
                    }
                }

                if self.state.rival_ahead_penalties > 0 && gap_a <= (self.state.rival_ahead_penalties as f32) + 1.2 && features.rival_pit_penalties {
                    if self.advised_penalty_rival != cur_ahead_u8 {
                        let pen = self.state.rival_ahead_penalties;
                        let prev_len = out.len();
                        self.emit(
                            out,
                            "ahead_penalty_window",
                            3,
                            format!("Heads up {drv}, {who} in front carries a {pen} second penalty. Don't force a risky crash, stay within {pen} seconds to take P{target_pos}."),
                            45.0,
                            now,
                        );
                        if out.len() > prev_len {
                            self.advised_penalty_rival = cur_ahead_u8;
                        }
                    }
                } else if self.advised_penalty_rival != cur_ahead_u8 {
                    self.advised_penalty_rival = None;
                }
            }
            if let Some(gap_b) = self.state.gap_behind_sec {
                let cur_behind_u8 = behind_idx.map(|i| i as u8);
                if gap_b > 2.3 && cur_behind_u8 == self.advised_chase_behind_rival {
                    self.advised_chase_behind_rival = None;
                }
                if gap_b <= 1.0 && ahead_idx.is_none_or(|ai| self.cars[ai].pit_status == 0) && behind_idx.is_some_and(|bi| self.cars[bi].pit_status == 0) {
                    self.was_under_1s_behind = true;
                } else if self.was_under_1s_behind && gap_b >= 1.6 && behind_idx.is_some_and(|bi| self.cars[bi].pit_status == 0) && features.pit_strategy {
                    self.was_under_1s_behind = false;
                    let who = self.state.rival_behind_name.clone();
                    self.emit(
                        out,
                        "drs_broken",
                        3,
                        format!("Mega driving, {drv}! You've pulled {gap_b:.1} seconds clear of {who} and broken his DRS. Breathe and look after your tyres."),
                        60.0,
                        now,
                    );
                }
                if gap_b <= 1.5 && self.state.closing_behind_sps <= -0.25 && self.state.safety_car == "Normal" && features.pit_strategy {
                    if self.advised_chase_behind_rival != cur_behind_u8 {
                        let who = self.state.rival_behind_name.clone();
                        let prev_len = out.len();
                        self.emit(
                            out,
                            "rival_closing_behind",
                            2,
                            format!("Watch behind {drv}, {who} is closing quickly at {gap_b:.1} seconds. Cover the inside line."),
                            60.0,
                            now,
                        );
                        if out.len() > prev_len {
                            self.advised_chase_behind_rival = cur_behind_u8;
                        }
                    }
                }
            }
            if self.state.drs_train_detected && self.state.current_lap >= 3 && self.state.safety_car == "Normal" && features.pit_strategy {
                self.emit(
                    out,
                    "drs_train_alert",
                    3,
                    format!("DRS train ahead, {drv}. Harvest your battery, save the fronts and wait for clean air or the undercut."),
                    150.0,
                    now,
                );
            }
        }

        if self.state.lap_invalid && !self.prev_invalid {
            if !self.state.is_race_session {
                self.emit(out, "lap_invalid", 2, format!("Lap time deleted for track limits, {drv}. Reset and go again."), 8.0, now);
            } else {
                self.track_limits_warnings = self.track_limits_warnings.saturating_add(1);
                if self.track_limits_warnings == 2 && features.track_hazards {
                    let msg = match self.bag_pick("black_and_white_flag", 3) {
                        0 => format!("Black and white flag for track limits, {drv}. One more and it's a three-second penalty, keep it inside the white lines."),
                        1 => "Final warning on track limits, mate. Give yourself a bit more margin on the exits.".into(),
                        _ => format!("Track limits strike two, {drv}. No more freebies, keep all four wheels clean."),
                    };
                    self.emit(out, "black_and_white_flag", 1, msg, 45.0, now);
                } else if features.position_race_updates {
                    let msg = match self.bag_pick("calm_after_mistake", 3) {
                        0 => format!("Forget that corner, {drv}. Reset, eyes forward, plenty of laps left."),
                        1 => "Small mistake, no drama. Shake it off and hit your marks next lap.".into(),
                        _ => "Lost a few tenths there, no panic. Keep your head in the game.".into(),
                    };
                    self.emit_paced(out, "calm_after_mistake", 3, msg, 60.0, 4.0, now);
                }
            }
        }
        self.prev_invalid = self.state.lap_invalid;

        let mut personal_best_just_fired = false;
        if self.state.best_lap_time > 0.0 && (self.prev_best_lap == 0.0 || self.state.best_lap_time < self.prev_best_lap - 0.01) {
            if self.prev_best_lap > 0.0 && self.state.current_lap >= 2 {
                let bf = self.state.best_lap_fmt.clone();
                let msg = match self.bag_pick("personal_best", 4) {
                    0 => format!("Personal best at {bf}, {drv}! Nice and tidy."),
                    1 => format!("New personal best, {bf}! Finding time everywhere, {drv}."),
                    2 => format!("That's a {bf}, personal best. Car looks planted!"),
                    _ => format!("Quickest lap of your race so far at {bf}, mega pace!"),
                };
                self.emit(out, "personal_best", 3, msg, 15.0, now);
                personal_best_just_fired = true;
            }
            self.prev_best_lap = self.state.best_lap_time;
        }

        // Category I & J: Advanced Race Strategy & Driving Coaching (Undercut, Fresh/Old Edge, Backmarker, DRS Missed, Dirty Air, Slipstream, ERS Straight)
        if self.state.is_race_session && self.state.pit_status == 0 && self.state.current_lap >= 3 {
            let laps_left = self.state.total_laps.saturating_sub(self.state.current_lap);
            if let Some(gap_a) = self.state.gap_ahead_sec {
                if let Some(ai) = ahead_idx {
                    let rival = self.cars[ai].name.clone();
                    let rival_age = self.cars[ai].tyre_age;
                    let rival_comp = self.cars[ai].tyre_compound.clone();
                    let rival_laps_behind = self.cars[ai].laps_behind_leader;
                    let my_laps_behind = self.cars[p_idx as usize].laps_behind_leader;

                    if (rival_laps_behind > my_laps_behind || self.cars[ai].fia_flag == "Blue") && gap_a <= 2.0 && features.track_hazards {
                        let msg = match self.bag_pick("lap_traffic_backmarker", 2) {
                            0 => format!("Backmarker ahead, {rival} is a lap down. He's got blue flags, pass him cleanly."),
                            _ => format!("Coming up on lapped traffic, {rival} ahead. Don't lose time behind him, stay decisive."),
                        };
                        self.emit_paced(out, "lap_traffic_backmarker", 2, msg, 35.0, 3.5, now);
                    } else if gap_a <= 1.8 && rival_age >= self.state.tyre_age_laps.saturating_add(8) && rival_comp != "-" && features.pit_strategy {
                        let msg = match self.bag_pick("fresh_old_ahead", 2) {
                            0 => format!("{rival} ahead is on {rival_age}-lap old {rival_comp}s. You've got a massive grip advantage, get it done."),
                            _ => format!("You're on much fresher rubber than {rival}. Be patient, his rears are going to fade."),
                        };
                        self.emit_paced(out, "fresh_vs_old_tyre_edge", 2, msg, 70.0, 3.5, now);
                    } else if gap_a <= 2.2 && self.state.tyre_age_laps >= 8 && self.cars[ai].pit_status == 0 && self.state.est_tyre_laps_left.is_some_and(|l| (1.5..=4.5).contains(&l)) && laps_left >= 5 && features.pit_strategy {
                        let next_c = self.state.next_compound_advice.clone();
                        let msg = match self.bag_pick("undercut_call", 3) {
                            0 => format!("Undercut is on against {rival}! Box this lap, push hard on the in-lap, we'll jump him in the pits."),
                            1 => format!("Let's pull the trigger on the undercut, {drv}. Box, box, give me everything into the pit entry."),
                            _ => format!("Time to undercut {rival}. Box this lap for {next_c}s, make the entry count."),
                        };
                        self.emit_paced(out, "undercut_call", 2, msg, 95.0, 3.5, now);
                    }
                    if (1.01..=1.25).contains(&gap_a) && !self.state.drs_allowed && self.state.sector == 3 && features.position_race_updates {
                        let msg = match self.bag_pick("drs_missed", 2) {
                            0 => format!("Just missed DRS by a tenth, {drv}. Nail Sector 3 and you'll have him next lap."),
                            _ => "Out of DRS range by a hair. Keep the pressure on, he's making small mistakes.".into(),
                        };
                        self.emit_paced(out, "drs_missed_detection", 3, msg, 65.0, 4.0, now);
                    }
                    if (0.4..=1.7).contains(&gap_a) && self.state.speed_kmh >= 270 && self.state.throttle_pct >= 95 && self.state.ers_percent >= 40.0 && features.position_race_updates {
                        let msg = match self.bag_pick("slipstream_tow", 2) {
                            0 => format!("Nice tow from {rival}, hold the slipstream as late as you can before pulling out."),
                            _ => "Big slipstream down the straight, deploy Overtake now!".into(),
                        };
                        self.emit_paced(out, "slipstream_tow", 3, msg, 70.0, 4.0, now);
                    }
                    if self.dirty_air_laps >= 2 && gap_a <= 1.3 && self.state.tyres_inner_temp[2].max(self.state.tyres_inner_temp[3]) >= 98 && features.tyre_temp_wear {
                        let msg = match self.bag_pick("dirty_air_warn", 2) {
                            0 => format!("Front tyres are cooking in {rival}'s dirty air. Either pull the trigger now or drop back a second to cool them."),
                            _ => format!("Heavy dirty air behind {rival}, {drv}. Move off-line on the straights to get some clean air into the brakes."),
                        };
                        self.emit_paced(out, "dirty_air_warn", 2, msg, 110.0, 3.5, now);
                    }
                }
            }
            if let Some(gap_b) = self.state.gap_behind_sec {
                if let Some(bi) = behind_idx {
                    let rival = self.cars[bi].name.clone();
                    let rival_age = self.cars[bi].tyre_age;
                    let rival_comp = self.cars[bi].tyre_compound.clone();
                    if gap_b <= 2.4 && rival_age <= 2 && self.state.tyre_age_laps >= rival_age.saturating_add(8) && rival_comp != "-" && features.pit_strategy {
                        self.emit_paced(
                            out,
                            "fresh_behind_threat",
                            2,
                            format!("Watch behind, {rival} is on brand new {rival_comp}s, he's going to come at you fast."),
                            70.0,
                            3.5,
                            now,
                        );
                    }
                }
                if gap_b >= 23.5 && self.state.current_lap >= 6 && laps_left >= 4 && self.state.pit_stops >= 1 && features.pit_strategy {
                    let rival = if self.state.rival_behind_name != "-" { self.state.rival_behind_name.clone() } else { "the car behind".into() };
                    let msg = match self.bag_pick("free_stop", 2) {
                        0 => format!("Gap behind is {gap_b:.1} seconds, we have a free pit stop window! Box for Softs if you want to hunt the fastest lap."),
                        _ => format!("Free stop in hand over {rival}, {drv}. Keep it clean, we've got full strategic freedom."),
                    };
                    self.emit_paced(out, "free_stop_available", 2, msg, 140.0, 4.0, now);
                }
            }
            if !self.no_more_stops_called && self.state.pit_stops >= 1 && laps_left >= 4 && self.state.est_tyre_laps_left.is_some_and(|l| l >= laps_left as f32 + 1.5) && features.pit_strategy {
                self.no_more_stops_called = true;
                let tyre = if self.state.tyre_compound != "-" { self.state.tyre_compound.clone() } else { "current".into() };
                let msg = match self.bag_pick("no_more_stops", 2) {
                    0 => format!("Last stint of the race, {drv}. Going to the chequered flag on these {tyre}s, pace yourself."),
                    _ => "No more stops from here. Look after these tyres and bring it home.".into(),
                };
                self.emit_paced(out, "no_more_stops", 2, msg, 240.0, 3.5, now);
            }
            if self.state.safety_car != "Normal" && self.state.max_tyre_wear >= 32.0 && tl > 500.0 && self.state.lap_distance_m >= tl * 0.80 && features.pit_strategy {
                self.emit_paced(out, "late_pit_call", 1, "In, in, in, in, in! Box now, box now!".into(), 30.0, 2.5, now);
            }
            if now - self.last_any_emit_at >= 135.0 && self.state.safety_car == "Normal" && self.state.fia_flag == "None" && self.state.max_tyre_wear < 55.0 && features.position_race_updates {
                let msg = match self.bag_pick("check_in_quiet", 3) {
                    0 => format!("All systems looking healthy, {drv}. Nice rhythm, just keep hitting your apexes."),
                    1 => format!("Quiet out there, {drv}, which is exactly how we like it. Gaps are stable, keep ticking off the laps."),
                    _ => format!("Car telemetry is spot on, {drv}. Smooth inputs, you're managing this stint brilliantly."),
                };
                self.emit_paced(out, "check_in_quiet", 3, msg, 150.0, 4.0, now);
            }
        }

        if self.state.penalties_sec > self.prev_penalties {
            let diff = self.state.penalties_sec - self.prev_penalties;
            self.emit(out, "penalty_added", 1, format!("{diff} second time penalty, {drv}. Head down, build the gap! Total now {} seconds.", self.state.penalties_sec), 5.0, now);
        }
        self.prev_penalties = self.state.penalties_sec;

        self.emit_session_and_driver_lifecycle_audio(me.driver_status, features, out, now);
        self.emit_position_band_audio(ahead_idx, behind_idx, features, out, now);

        if self.state.current_lap > self.prev_lap_num && self.state.current_lap >= 1 {
            let is_new = self.prev_lap_num >= 1;
            let completed_lap_num = self.prev_lap_num;
            self.prev_lap_num = self.state.current_lap;
            if self.state.max_tyre_wear > 0.0 {
                self.stint_wear_history.insert(self.state.current_lap, self.state.max_tyre_wear);
            }
            if self.state.fuel_in_tank_kg > 0.0 {
                self.fuel_lap_history.insert(self.state.current_lap, self.state.fuel_in_tank_kg);
                if self.fuel_lap_history.len() >= 2 {
                    let first = *self.fuel_lap_history.iter().next().unwrap().1;
                    let first_k = *self.fuel_lap_history.keys().next().unwrap();
                    let last = *self.fuel_lap_history.iter().next_back().unwrap().1;
                    let last_k = *self.fuel_lap_history.keys().next_back().unwrap();
                    let burned = first - last;
                    let span = (last_k - first_k).max(1) as f32;
                    if burned > 0.05 {
                        self.state.fuel_burn_per_lap_kg = Some(((burned / span) * 100.0).round() / 100.0);
                    }
                }
            }
            self.recompute_strategy();
            self.record_completed_lap_programme(is_new, completed_lap_num, me.last_lap_time);
            // Dirty air lap counter + Tyre cliff + Plan B + Late-race focus + Track rubbering in
            if is_new && self.state.is_race_session && self.state.pit_status == 0 {
                if self.state.gap_ahead_sec.is_some_and(|g| g <= 1.3) {
                    if self.dirty_air_last_lap != completed_lap_num {
                        self.dirty_air_last_lap = completed_lap_num;
                        self.dirty_air_laps = self.dirty_air_laps.saturating_add(1);
                    }
                } else {
                    self.dirty_air_laps = 0;
                }
                if self.state.max_tyre_wear >= 60.0 && self.last_stint_lap_time > 20.0 && me.last_lap_time >= self.last_stint_lap_time + 0.65 && features.tyre_temp_wear {
                    let tenths = ((me.last_lap_time - self.last_stint_lap_time) * 10.0).round() as i32;
                    let tyre = if self.state.tyre_compound != "-" { self.state.tyre_compound.clone() } else { "current".into() };
                    let msg = match self.bag_pick("tyre_cliff", 2) {
                        0 => format!("Pace is dropping off the cliff now, {drv}. Losing {tenths} tenths a lap, we need to box soon."),
                        _ => format!("Those {tyre}s have hit the cliff. Manage the rears until we pull you in."),
                    };
                    self.emit_paced(out, "tyre_cliff_warning", 1, msg, 75.0, 3.0, now);
                }
                if me.last_lap_time > 20.0 && (self.last_stint_lap_time <= 0.0 || me.last_lap_time < self.last_stint_lap_time) {
                    self.last_stint_lap_time = me.last_lap_time;
                }
                let rem_laps = self.state.total_laps.saturating_sub(self.state.current_lap);
                if !self.plan_b_called_stint && self.state.current_lap >= 5 && rem_laps >= 6 && self.state.est_tyre_laps_left.is_some_and(|l| l + 3.5 < rem_laps as f32) && features.pit_strategy {
                    self.plan_b_called_stint = true;
                    let ext = 3u8;
                    let msg = match self.bag_pick("plan_b_switch", 3) {
                        0 => format!("We're switching to Plan B, {drv}. Confirm Plan B, extending this stint by {ext} laps."),
                        1 => "Tyre deg is higher than predicted, moving to Plan C. Standby for pit window update.".into(),
                        _ => "What do you think about Plan B? Fronts holding up okay to go longer?".into(),
                    };
                    self.emit_paced(out, "plan_b_switch", 2, msg, 180.0, 3.5, now);
                }
                if self.state.total_laps >= 14 && rem_laps == 10 && features.position_race_updates {
                    let msg = match self.bag_pick("stay_focused_late", 2) {
                        0 => format!("Ten laps to go, {drv}. Don't switch off now, keep the concentration razor sharp."),
                        _ => "Closing stages now, mate. No silly risks, just clean laps to the flag.".into(),
                    };
                    self.emit_paced(out, "stay_focused_late_race", 3, msg, 120.0, 4.0, now);
                }
            }
            if is_new && self.raw_weather <= 1 && self.state.current_lap >= 6 && me.best_overall_s1_ms > 0 && me.best_overall_s2_ms > 0 {
                let best_sum = (me.best_overall_s1_ms as u32) + (me.best_overall_s2_ms as u32);
                if self.prev_overall_best_ms > 0 && best_sum + 350 < self.prev_overall_best_ms && features.position_race_updates {
                    self.emit_paced(out, "track_rubbering_in", 3, "Track is rubbering in nicely, grip is coming to you every lap.".into(), 180.0, 4.0, now);
                }
                if self.prev_overall_best_ms == 0 || best_sum < self.prev_overall_best_ms {
                    self.prev_overall_best_ms = best_sum;
                }
            }
            self.consecutive_purple_s1 = false;
            if is_new && self.state.is_race_session && !self.prev_player_lap_invalid && self.state.pit_status == 0 && completed_lap_num >= 2 {
                self.clean_lap_streak = self.clean_lap_streak.saturating_add(1);
                if matches!(self.clean_lap_streak, 3 | 6 | 9) && features.position_race_updates && !personal_best_just_fired {
                    let msg = match self.clean_lap_streak {
                        3 => format!("Mega consistency, {drv}! Three clean laps right on the money, looking strong."),
                        6 => format!("Six clean laps in a row, {drv}! Textbook pace, tyres looking great."),
                        _ => format!("Clinical driving, {drv}! {} clean laps on the bounce, you're in complete control.", self.clean_lap_streak),
                    };
                    self.emit(out, "pace_appreciation", 3, msg, 90.0, now);
                }
            } else if self.prev_player_lap_invalid || self.state.pit_status != 0 {
                self.clean_lap_streak = 0;
            }
            let laps_left = self.state.total_laps.saturating_sub(self.state.current_lap);
            let mut milestone_fired = false;
            if is_new && self.state.is_race_session && self.state.total_laps > 0 && self.state.current_lap == self.state.total_laps {
                self.emit(out, "final_lap", 1, format!("Last lap, mate! P{}, keep it clean and empty the battery to the chequered flag!", self.state.position), 60.0, now);
                milestone_fired = true;
            } else if is_new && self.state.is_race_session && self.state.total_laps > 3 && self.state.current_lap + 1 == self.state.total_laps {
                if self.state.gap_ahead_sec.is_some_and(|g| g <= 2.2) {
                    self.emit(out, "hammer_time", 2, format!("Hammertime {drv}, two laps left and {} is within range! Push every tenth!", self.state.rival_ahead_name), 60.0, now);
                } else if features.position_race_updates {
                    self.emit(out, "two_laps_left", 2, format!("Two laps to go, {drv}! Currently P{}, keep the rhythm clean to the flag!", self.state.position), 60.0, now);
                }
                milestone_fired = true;
            } else if is_new && self.state.is_race_session && self.state.total_laps >= 10 && laps_left == 5 && features.position_race_updates {
                let gap_txt = self.state.gap_ahead_sec.map(|g| format!("Gap ahead {g:.1} seconds.")).unwrap_or_else(|| "Clear air ahead.".into());
                self.emit(out, "five_laps_left", 3, format!("Five to go, {drv}! Currently P{}. {gap_txt} Bring it home!", self.state.position), 60.0, now);
                milestone_fired = true;
            } else if is_new && self.state.is_race_session && self.state.total_laps >= 8 && self.state.current_lap == (self.state.total_laps / 2) + 1 && features.position_race_updates {
                self.emit(out, "half_distance", 3, format!("Half distance at {}, {drv}! Running P{}, {laps_left} laps left, tyres at {:.0} percent wear.", self.state.track_name, self.state.position, self.state.max_tyre_wear), 60.0, now);
                milestone_fired = true;
            }

            if is_new && self.state.is_race_session && self.state.current_lap >= 4 && self.state.current_lap % 4 == 0 && features.lap_ai_briefing {
                let lap_c = self.state.current_lap;
                let gap_txt = match self.state.gap_ahead_sec {
                    Some(g) => format!("gap {g:.1} seconds to {}", self.state.rival_ahead_name),
                    None => "leading in clean air".into(),
                };
                let msg = format!(
                    "Lap {lap_c} of {}: {drv}, currently P{}, {gap_txt}. Tyres at {:.0} percent wear, fuel {:+.1} laps. {}.",
                    self.state.total_laps, self.state.position, self.state.max_tyre_wear, self.state.fuel_remaining_laps, self.state.pit_window_advice
                );
                self.emit(out, &format!("lap_brief_{lap_c}"), 3, msg, 30.0, now);
            } else if !milestone_fired && is_new && self.state.is_race_session && self.state.current_lap >= 2 && self.state.current_lap % 2 == 0 && features.lap_ai_briefing && features.position_race_updates {
                let lap_c = self.state.current_lap;
                let pos = self.state.position;
                let summary = match pos {
                    1 => self.state.gap_behind_sec.map(|g| format!("leading {} by {g:.1} seconds", self.state.rival_behind_name)).unwrap_or_else(|| "leading the field".into()),
                    _ => match self.state.gap_ahead_sec {
                        Some(g) => format!("P{pos}, gap {g:.1} seconds to {}", self.state.rival_ahead_name),
                        None => format!("P{pos}"),
                    },
                };
                self.emit(out, &format!("lap_check_{lap_c}"), 3, format!("Lap {lap_c}: {drv}, {summary}. Battery {:.0} percent, fuel {:+.1} laps.", self.state.ers_percent, self.state.fuel_remaining_laps), 20.0, now);
            }

            if is_new && !self.state.is_race_session && !personal_best_just_fired && me.last_lap_time > 15.0 && features.position_race_updates {
                let leader_gap = self.state.gap_to_leader_sec.map(|g| if g <= 0.005 { "fastest so far".into() } else { format!("plus {g:.2} seconds to P1") }).unwrap_or_default();
                self.emit(out, &format!("quali_lap_{completed_lap_num}"), 3, format!("Lap {completed_lap_num} in {}, {drv}, P{}. {leader_gap}", self.state.last_lap_fmt, self.state.position), 12.0, now);
            }
            if is_new && !self.state.is_race_session && me.sector1_ms > 0 && me.sector1_ms <= me.best_overall_s1_ms && me.best_overall_s1_ms > 0 {
                self.emit(out, "purple_s1", 3, format!("Purple Sector 1, {drv}! Mega rhythm through the opening sector, keep it hooked up!"), 45.0, now);
            }
        }

        // Mark session Fastest Lap holder across ranked cars for purple F1 TV tower badge
        let mut fl_idx = self.fastest_lap_car_idx;
        let mut best_fl = 1e9_f32;
        for &ci in &ranked_indices {
            self.cars[ci].has_fastest_lap = false;
            let bt = self.cars[ci].best_lap_time;
            if bt > 15.0 && bt < best_fl {
                best_fl = bt;
                fl_idx = Some(ci as u8);
            }
        }
        if let Some(fi) = fl_idx {
            if let Some(c) = self.cars.get_mut(fi as usize) {
                c.has_fastest_lap = true;
                if self.state.fastest_lap_time <= 0.0 && c.best_lap_time > 15.0 {
                    self.state.fastest_lap_driver = c.name.clone();
                    self.state.fastest_lap_time = c.best_lap_time;
                    self.state.fastest_lap_fmt = c.best_lap_fmt.clone();
                }
            }
        }

        // Keep Leaderboard in snapshot exact
        self.state.leaderboard = ranked_indices.into_iter().map(|i| self.cars[i].clone()).collect();
        self.leaderboard_ver = self.leaderboard_ver.wrapping_add(1);
        self.state.pit_stops = self.cars[p_idx as usize].pit_stops;
        completed_lap_rec
    }

    fn update_sector_analysis(&mut self) {
        let s = &mut self.state;
        let pairs = [
            (1u8, s.pb_s1_ms, s.overall_best_s1_ms),
            (2u8, s.pb_s2_ms, s.overall_best_s2_ms),
            (3u8, s.pb_s3_ms, s.overall_best_s3_ms),
        ];
        let mut worst: Option<(u8, i32)> = None;
        for (sec, my, best) in pairs {
            if my > 0 && best > 0 {
                let d = my as i32 - best as i32;
                if worst.is_none_or(|(_, wd)| d > wd) {
                    worst = Some((sec, d));
                }
            }
        }
        s.weakest_sector_advice = match worst {
            None => "No full sector comparison yet".into(),
            Some((_, d)) if d <= 30 => "All sectors are purple-competitive against session best".into(),
            Some((sec, d)) => format!("Biggest time loss in Sector {sec} (+{:.3}s off session best)", d as f32 / 1000.0),
        };
    }

    fn handle_car_setup(&mut self, pkt: PacketCarSetupData, p_idx: u8) {
        let Some(cs) = pkt.car_setups.get(p_idx as usize) else { return };
        let key = (cs.front_wing, cs.rear_wing);
        if self.aero_setup_key.is_some_and(|prev| prev != key) {
            self.reset_aero_accumulators();
        }
        self.aero_setup_key = Some(key);
        self.state.car_setup = CarSetupSnapshot {
            has_setup: true,
            front_wing: cs.front_wing,
            rear_wing: cs.rear_wing,
            on_throttle_diff_pct: cs.on_throttle,
            off_throttle_diff_pct: cs.off_throttle,
            front_camber: (cs.front_camber * 100.0).round() / 100.0,
            rear_camber: (cs.rear_camber * 100.0).round() / 100.0,
            front_toe: (cs.front_toe * 100.0).round() / 100.0,
            rear_toe: (cs.rear_toe * 100.0).round() / 100.0,
            front_suspension: cs.front_suspension,
            rear_suspension: cs.rear_suspension,
            front_arb: cs.front_anti_roll_bar,
            rear_arb: cs.rear_anti_roll_bar,
            front_ride_height: cs.front_suspension_height,
            rear_ride_height: cs.rear_suspension_height,
            brake_pressure_pct: cs.brake_pressure,
            brake_bias_pct: cs.brake_bias,
            ballast: cs.ballast,
            fuel_load_kg: (cs.fuel_load * 10.0).round() / 10.0,
        };
        self.recompute_aero_verdict();
    }

    fn handle_car_telemetry(
        &mut self,
        pkt: PacketCarTelemetryData,
        p_idx: u8,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) {
        for (i, ct) in pkt.car_telemetry_data.iter().enumerate().take(22) {
            let car = &mut self.cars[i];
            car.speed_kmh = ct.speed;
            car.drs_active = ct.drs != 0;
            let wheels_off = ct.surface_type.iter().filter(|&&s| is_off_track_surface(s)).count();
            car.off_track = wheels_off >= 3 && car.pit_status == 0 && car.result_status == "Active";
        }
        let Some(t) = pkt.car_telemetry_data.get(p_idx as usize) else { return };
        self.last_throttle = t.throttle;
        self.last_brake = t.brake;
        self.last_steer = t.steer;

        // Exact raw in-game cockpit fields
        self.state.speed_kmh = t.speed;
        self.state.throttle_pct = (t.throttle * 100.0).round() as u8;
        self.state.brake_pct = (t.brake * 100.0).round() as u8;
        self.state.clutch_pct = t.clutch;
        self.state.steer_pct = (t.steer * 100.0).round() as i16;
        self.state.rev_lights_pct = t.rev_lights_percent;
        self.state.gear = t.gear;
        self.state.suggested_gear = pkt.suggested_gear;
        self.state.rpm = t.engine_rpm;
        self.state.drs_active = t.drs != 0;
        self.state.off_track = self.cars[p_idx as usize].off_track;
        self.state.brakes_temp = t.brakes_temperature;
        self.state.tyres_surface_temp = t.tyres_surface_temperature;
        self.state.tyres_inner_temp = t.tyres_inner_temperature;
        self.state.tyres_pressure = [
            (t.tyres_pressure[0] * 10.0).round() / 10.0,
            (t.tyres_pressure[1] * 10.0).round() / 10.0,
            (t.tyres_pressure[2] * 10.0).round() / 10.0,
            (t.tyres_pressure[3] * 10.0).round() / 10.0,
        ];
        self.state.surface_types = t.surface_type;
        self.state.surface_names = [
            surface_type_name(t.surface_type[0]).into(),
            surface_type_name(t.surface_type[1]).into(),
            surface_type_name(t.surface_type[2]).into(),
            surface_type_name(t.surface_type[3]).into(),
        ];
        self.state.engine_temp_c = t.engine_temperature;
        let cur_peak_in = *self.state.tyres_inner_temp.iter().max().unwrap_or(&0);
        if cur_peak_in > self.stint_peak_inner_c {
            self.stint_peak_inner_c = cur_peak_in;
        }

        if self.state.pit_status == 1 && !self.state.pit_limiter_active && self.state.speed_kmh > (self.pit_speed_limit as u16) + 3 {
            self.emit(
                out,
                "pit_speeding_warn",
                0,
                format!("Slow down! Exceeding pit lane speed limit, get on the limiter at {} kilometres per hour!", self.pit_speed_limit),
                6.0,
                now,
            );
        }
        if self.chequered_flag_seen && self.state.pit_status == 0 && (30..=145).contains(&self.state.speed_kmh) && features.position_race_updates {
            let drv = self.player_call_name();
            let msg = match self.bag_pick("cooldown_lap_radio", 3) {
                0 => format!("Mode slow, {drv}. Pick up plenty of rubber off-line and bring her back to the pit lane."),
                1 => "Switch to fail-safe, harvest everything, and wave to the crowd on the cooldown lap!".into(),
                _ => format!("Great shift today, {drv}. Cool the brakes, pick up marbles, and park it at the board."),
            };
            self.emit_paced(out, "cooldown_lap_radio", 2, msg, 180.0, 3.5, now);
        }

        if features.tyre_temp_wear {
            let max_in = *self.state.tyres_inner_temp.iter().max().unwrap_or(&0);
            let avg_in = self.state.tyres_inner_temp.iter().map(|&v| v as f32).sum::<f32>() / 4.0;
            self.avg_tyre_inner_c = avg_in;
            let comp = self.state.tyre_compound.to_ascii_lowercase();
            let (tmin, tmax) = if comp.contains("inter") {
                (65.0, 88u8)
            } else if comp.contains("wet") {
                (55.0, 78u8)
            } else if comp.contains("soft") {
                (85.0, 102u8)
            } else if comp.contains("hard") {
                (95.0, 110u8)
            } else {
                (90.0, 105u8)
            };
            if max_in >= tmax + 3 && self.state.speed_kmh > 60 {
                let drv = self.player_call_name();
                let rear_hot = self.state.tyres_inner_temp[0].max(self.state.tyres_inner_temp[1]) >= tmax + 3;
                let msg = match self.bag_pick("tyre_hot", 3) {
                    0 => if rear_hot {
                        format!("Rears are getting spicy at {max_in} degrees, {drv}. Smooth out the throttle exits.")
                    } else {
                        format!("Core tyre temperatures reaching {max_in} degrees, manage them through high-speed corners.")
                    },
                    1 => format!("Surface temps spiking to {max_in} degrees. Give the tyres half a lap to breathe."),
                    _ => format!("Tyres are overheating, {drv}. Less sliding through the fast sweepers."),
                };
                self.emit(out, "tyre_hot", 2, msg, 60.0, now);
            } else if avg_in > 0.0 && avg_in < tmin - 12.0 && self.state.speed_kmh > 110 && self.state.tyre_age_laps <= 2 {
                self.emit(out, "tyre_cold", 3, format!("Tyres are still cold at {:.0} degrees, watch front grip on turn-in.", avg_in), 90.0, now);
            }
            let temps = self.state.tyres_inner_temp; // RL, RR, FL, FR
            let f_diff = (temps[2] as i16 - temps[3] as i16).abs();
            let r_diff = (temps[0] as i16 - temps[1] as i16).abs();
            if self.state.speed_kmh > 90 && (f_diff >= 10 || r_diff >= 10) && max_in >= 92 {
                let (hot_lbl, hot_t) = if f_diff >= r_diff {
                    if temps[2] >= temps[3] { ("front left", temps[2]) } else { ("front right", temps[3]) }
                } else if temps[0] >= temps[1] {
                    ("rear left", temps[0])
                } else {
                    ("rear right", temps[1])
                };
                self.emit(
                    out,
                    "tyre_temp_asym",
                    3,
                    format!("Thermal spike on the {hot_lbl} at {hot_t} degrees, ease steering load on that side."),
                    70.0,
                    now,
                );
            }
            let max_psi = self.state.tyres_pressure.into_iter().fold(0.0_f32, f32::max);
            if self.state.speed_kmh > 100 && max_psi >= 25.2 {
                let names = ["rear left", "rear right", "front left", "front right"];
                let idx = self.state.tyres_pressure.iter().enumerate().max_by(|a, b| a.1.total_cmp(b.1)).map(|(i, _)| i).unwrap_or(0);
                self.emit_paced(
                    out,
                    "tyre_pressure_warning",
                    2,
                    format!("Tyre pressures climbing high on the {}, keep them out of the marbles and avoid sliding.", names[idx]),
                    95.0,
                    3.5,
                    now,
                );
            }
            let max_brk = *self.state.brakes_temp.iter().max().unwrap_or(&0);
            let avg_brk = self.state.brakes_temp.iter().map(|&v| v as f32).sum::<f32>() / 4.0;
            if max_brk >= 880 && self.state.speed_kmh > 80 {
                self.emit(out, "brake_hot", 2, format!("Brake temperatures high at {max_brk} degrees, shift brake balance or lift into braking zones."), 75.0, now);
            } else if avg_brk > 20.0 && avg_brk < 210.0 && self.state.speed_kmh >= 150 && self.state.tyre_age_laps == 0 && self.state.lap_distance_m >= 900.0 && self.state.pit_status == 0 {
                self.emit(out, "brake_cold", 3, "Brakes are still cold, build temperature steadily before heavy stops.".into(), 90.0, now);
            }
        }
        if features.track_hazards {
            if self.state.off_track && self.state.speed_kmh >= 35 {
                let since = *self.player_off_track_since.get_or_insert(now);
                if now - since >= 1.1 {
                    self.emit(out, "off_track_excursion", 2, "Off track, take it steady and rejoin cleanly watching traffic.".into(), 22.0, now);
                }
            } else {
                self.player_off_track_since = None;
            }
        }
        if features.damage_alerts && self.state.engine_temp_c >= 122 && self.state.speed_kmh >= 60 {
            self.emit(out, "engine_hot", 2, format!("Engine temperature climbing to {} degrees, get clean air on the straight if you can.", self.state.engine_temp_c), 70.0, now);
        }
    }

    fn handle_car_status(
        &mut self,
        pkt: PacketCarStatusData,
        p_idx: u8,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) {
        for (i, cs) in pkt.car_status_data.iter().enumerate().take(22) {
            let idx = i as u8;
            let vis = visual_compound_name(cs.visual_tyre_compound);
            let act = actual_compound_name(cs.actual_tyre_compound);
            let label = if !act.is_empty() { act } else if !vis.is_empty() { vis } else { "-" };
            if label != "-" {
                let old_tyre = self.prev_car_tyre.insert(idx, label.into());
                if features.rival_pit_penalties
                    && idx != p_idx
                    && self.state.is_race_session
                    && self.state.current_lap >= 2
                    && old_tyre.as_deref().is_some_and(|old| old != "-" && old != label)
                {
                    let pos = self.cars[i].position;
                    let pit_st = self.cars[i].pit_status;
                    let recent_exit = self.cooldowns.get(&format!("pit_exit_{idx}")).is_some_and(|&t| now - t < 10.0);
                    if !recent_exit && pos > 0 && ((pos as i16 - self.state.position as i16).abs() <= 5 || pos <= 5 || self.cars[i].is_teammate) {
                        let nm = self.driver_name_for(idx, pos);
                        let msg = if pit_st > 0 {
                            format!("{nm} boxing in P{pos}, fitting {label} tyres.")
                        } else {
                            format!("Tyre update: {nm} in P{pos} switched onto {label} tyres.")
                        };
                        self.emit(out, "rival_tyre_swap", 3, msg, 18.0, now);
                    }
                }
                let car = &mut self.cars[i];
                car.tyre_compound = label.into();
                car.tyre_code = compound_code(label).into();
            }
            let car = &mut self.cars[i];
            car.tyre_age = cs.tyres_age_laps;
            car.tyre_wear_max = *cs.tyres_wear.iter().max().unwrap_or(&0) as f32;
            car.fia_flag = fia_flag_name(cs.vehicle_fia_flags).into();
            car.wing_dmg_max = cs.front_left_wing_damage.max(cs.front_right_wing_damage).max(cs.rear_wing_damage);
            car.engine_dmg = cs.engine_damage;
            car.gearbox_dmg = cs.gear_box_damage;
            car.ers_pct = ((cs.ers_store_energy / 4_000_000.0) * 100.0).clamp(0.0, 100.0).round();
            car.ers_mode = ers_mode_name(cs.ers_deploy_mode).into();
            car.fuel_remaining_laps = (cs.fuel_remaining_laps * 100.0).round() / 100.0;
        }
        let Some(c) = pkt.car_status_data.get(p_idx as usize) else { return };

        let old_age = self.state.tyre_age_laps;
        let vis = visual_compound_name(c.visual_tyre_compound);
        let act = actual_compound_name(c.actual_tyre_compound);
        let label = if !act.is_empty() { act } else if !vis.is_empty() { vis } else { "-" };
        if label != "-" {
            self.state.tyre_compound = label.into();
            self.state.tyre_code = compound_code(label).into();
        }
        self.state.tyre_age_laps = c.tyres_age_laps;
        if old_age >= 2 && c.tyres_age_laps <= 1 {
            self.stint_wear_history.clear();
            self.state.wear_per_lap_pct = 0.0;
            self.state.est_tyre_laps_left = None;
            self.wheel_wear_deltas.clear();
            self.prev_lap_start_wear = None;
            self.stint_peak_inner_c = 0;
            self.plan_b_called_stint = false;
            self.last_stint_lap_time = 0.0;
            self.state.programme.stint = StintOptSnapshot::default();
            self.programme_ver = self.programme_ver.wrapping_add(1);
        }
        self.state.tyres_wear = [
            c.tyres_wear[0] as f32,
            c.tyres_wear[1] as f32,
            c.tyres_wear[2] as f32,
            c.tyres_wear[3] as f32,
        ];
        self.state.tyres_damage = c.tyres_damage;
        self.state.max_tyre_wear = self.state.tyres_wear.into_iter().fold(0.0_f32, f32::max);
        self.state.puncture_detected = c.tyres_damage.iter().any(|&d| d >= 60);

        self.state.tc_level = c.traction_control;
        self.state.abs_active = c.anti_lock_brakes != 0;
        self.state.fuel_in_tank_kg = (c.fuel_in_tank * 100.0).round() / 100.0;
        self.state.fuel_capacity_kg = (c.fuel_capacity * 10.0).round() / 10.0;
        self.state.fuel_remaining_laps = (c.fuel_remaining_laps * 100.0).round() / 100.0;
        self.state.fuel_mix = fuel_mix_name(c.fuel_mix).into();
        self.state.brake_bias_pct = c.front_brake_bias;
        self.state.pit_limiter_active = c.pit_limiter_status != 0;
        self.state.max_rpm = if c.max_rpm > 0 { c.max_rpm } else { 13000 };
        self.state.idle_rpm = if c.idle_rpm > 0 { c.idle_rpm } else { 3500 };
        self.state.max_gears = if c.max_gears > 0 { c.max_gears } else { 8 };
        self.state.drs_allowed = c.drs_allowed != 0;
        self.state.drs_fault = c.drs_fault != 0;
        self.state.drs_distance_m = c.drs_activation_distance;
        self.state.ers_percent = ((c.ers_store_energy / 4_000_000.0) * 100.0).clamp(0.0, 100.0).round();
        self.state.ers_mode = ers_mode_name(c.ers_deploy_mode).into();
        let dep_mj = (c.ers_deployed_this_lap / 1_000_000.0 * 100.0).round() / 100.0;
        let mguk = (c.ers_harvested_mguk / 1_000_000.0 * 100.0).round() / 100.0;
        let mguh = (c.ers_harvested_mguh / 1_000_000.0 * 100.0).round() / 100.0;
        self.state.ers_deployed_this_lap_mj = dep_mj;
        self.state.ers_harvested_mguk_mj = mguk;
        self.state.ers_harvested_mguh_mj = mguh;
        self.state.ers_harvested_this_lap_mj = ((mguk + mguh) * 100.0).round() / 100.0;
        self.state.ers_lap_allowance_left_mj = ((4.0 - dep_mj).max(0.0) * 100.0).round() / 100.0;
        self.state.fia_flag = fia_flag_name(c.vehicle_fia_flags).into();
        self.state.front_left_wing_dmg = c.front_left_wing_damage;
        self.state.front_right_wing_dmg = c.front_right_wing_damage;
        self.state.rear_wing_dmg = c.rear_wing_damage;
        self.state.engine_dmg = c.engine_damage;
        self.state.gearbox_dmg = c.gear_box_damage;
        if self.prev_lap_start_fuel.is_none() && self.state.fuel_in_tank_kg > 0.1 {
            self.prev_lap_start_fuel = Some(self.state.fuel_in_tank_kg);
        }
        if self.prev_lap_start_wear.is_none() && self.state.pit_status == 0 {
            self.prev_lap_start_wear = Some(self.state.tyres_wear);
        }
        self.recompute_strategy();
        self.recompute_programme_metrics();
        self.recompute_aero_verdict();

        if features.damage_alerts {
            if self.state.drs_fault && !self.prev_drs_fault {
                self.emit(out, "drs_fault", 1, "Warning, we have a mechanical DRS fault. The rear flap will not open!".into(), 30.0, now);
            }
            self.prev_drs_fault = self.state.drs_fault;

            if self.state.puncture_detected && !self.prev_puncture {
                let w_names = ["rear left", "rear right", "front left", "front right"];
                let w_idx = c.tyres_damage.iter().enumerate().max_by_key(|&(_, d)| d).map(|(i, _)| i).unwrap_or(0);
                self.emit(out, "tyre_puncture", 0, format!("Puncture on the {}! Keep it safe and box this lap!", w_names[w_idx]), 20.0, now);
            }
            self.prev_puncture = self.state.puncture_detected;

            let wing_max = c.front_left_wing_damage.max(c.front_right_wing_damage);
            if wing_max >= self.prev_wing_dmg.saturating_add(3) && wing_max >= 3 {
                let side = if c.front_left_wing_damage >= c.front_right_wing_damage { "left" } else { "right" };
                let drv = self.player_call_name();
                if wing_max >= 35 {
                    self.emit(out, "wing_dmg_crit", 1, format!("Heavy {side} front wing damage at {wing_max} percent! Box this lap for a nose change."), 25.0, now);
                } else if wing_max >= 12 {
                    self.emit(out, "wing_dmg_light", 2, format!("Minor {side} front wing damage at {wing_max} percent, stay out for now."), 30.0, now);
                } else {
                    let msg = match self.bag_pick("wall_scrape", 2) {
                        0 => format!("Bit close to the barrier there, {drv}. Checking aero and front wing sensors now."),
                        _ => "Brush with the wall, mate. Feel any vibration on the steering?".into(),
                    };
                    self.emit(out, "wing_dmg_chip", 2, msg, 40.0, now);
                }
            }
            self.prev_wing_dmg = wing_max;

            if c.rear_wing_damage >= 15 {
                self.emit(out, "rear_wing_dmg_warn", 2, format!("Rear wing damage at {} percent, watch rear stability on high-speed corners.", c.rear_wing_damage), 60.0, now);
            }

            if c.engine_damage >= 68 {
                self.emit(out, "pu_wear_warn", 2, format!("Power unit wear high at {} percent, short-shift when safe to protect reliability.", c.engine_damage), 120.0, now);
            }
            if c.gear_box_damage >= 68 {
                self.emit(out, "gbx_wear_warn", 2, format!("Gearbox wear critical at {} percent, avoid aggressive downshifts.", c.gear_box_damage), 120.0, now);
            }
        }

        if features.tyre_temp_wear {
            let drv = self.player_call_name();
            let w_pct = self.state.max_tyre_wear;
            if w_pct >= 70.0 && self.state.pit_status == 0 && !self.state.puncture_detected {
                self.emit(out, "tyre_crit", 1, format!("Rubber's nearly gone at {w_pct:.0} percent, {drv}! Don't risk a blowout, box this lap."), 50.0, now);
            } else if w_pct >= 58.0 && self.state.pit_status == 0 {
                let msg = match self.bag_pick("tyre_warn", 2) {
                    0 => format!("Wear is hitting {w_pct:.0} percent now. Start thinking about how much life is left in them."),
                    _ => format!("Tyres reaching {w_pct:.0} percent wear, pit window coming up."),
                };
                self.emit(out, "tyre_warn", 2, msg, 90.0, now);
            }
            let w = self.state.tyres_wear;
            let fw_diff = (w[2] - w[3]).abs();
            let rw_diff = (w[0] - w[1]).abs();
            if self.state.max_tyre_wear >= 25.0 && (fw_diff >= 12.0 || rw_diff >= 12.0) && self.state.pit_status == 0 {
                let (w_lbl, w_val) = if fw_diff >= rw_diff {
                    if w[2] >= w[3] { ("front left", w[2]) } else { ("front right", w[3]) }
                } else if w[0] >= w[1] {
                    ("rear left", w[0])
                } else {
                    ("rear right", w[1])
                };
                self.emit(out, "tyre_wear_asym", 3, format!("Noticeable wear bias on the {w_lbl} at {:.0} percent, smooth turn-in to save that corner.", w_val), 110.0, now);
            }

            let is_wet_rubber = self.state.tyre_compound.contains("Inter") || self.state.tyre_compound.contains("Wet");
            if is_wet_rubber && self.raw_weather <= 1 && self.avg_tyre_inner_c >= 88.0 && self.state.pit_status == 0 {
                let since = *self.dry_wet_tyre_since.get_or_insert(now);
                if now - since >= 8.0 {
                    let msg = match self.bag_pick("dry_line_forming", 2) {
                        0 => "Dry line is appearing, keep those Intermediates cool by dipping onto the wet patches on the straights.".into(),
                        _ => "Inters are getting hot on the dry line, hunt for damp asphalt on the straights until we switch to slicks.".into(),
                    };
                    self.emit(out, "track_drying_crossover", 2, msg, 75.0, now);
                }
            } else {
                self.dry_wet_tyre_since = None;
            }
        }

        if features.pit_strategy && self.state.is_race_session && self.state.pit_status == 0 && self.state.total_laps > 0 {
            let drv = self.player_call_name();
            let laps_left = self.state.total_laps.saturating_sub(self.state.current_lap);
            if laps_left > 2 && self.state.est_tyre_laps_left.is_some_and(|l| l <= 1.5) {
                let next_c = self.state.next_compound_advice.clone();
                let msg = match self.bag_pick("box_call", 3) {
                    0 => format!("Box, box, {drv}. Box this lap for {next_c}s. Confirm."),
                    1 => format!("Pit this lap, pit this lap! Watch the pit entry speed, {next_c} tyres waiting for you."),
                    _ => format!("Time to come in, {drv}. Box this lap, hit your marks in the pit box."),
                };
                self.emit(out, "pit_window_open", 1, msg, 60.0, now);
            } else if laps_left > 4 && self.state.current_lap >= 3 {
                if let Some(est) = self.state.est_tyre_laps_left {
                    let target = (est.round() as u8).min(laps_left);
                    if (3..=10).contains(&target) && self.state.max_tyre_wear >= 30.0 {
                        let drv = self.player_call_name();
                        self.emit(
                            out,
                            "tyre_stint_plan",
                            3,
                            format!("These {} tyres need to go {target} more laps, {drv}. Manage the rears gently.", self.state.tyre_compound),
                            140.0,
                            now,
                        );
                    }
                }
            }
        }

        if features.fuel_ers_alerts && self.state.is_race_session && self.state.total_laps > 0 && self.state.current_lap >= 2 {
            let drv = self.player_call_name();
            let rem = self.state.fuel_remaining_laps.abs();
            if self.state.fuel_remaining_laps <= -1.2 {
                let msg = match self.bag_pick("fuel_minus", 2) {
                    0 => format!("Fuel target is minus {rem:.1} laps, {drv}. Drop to Lean on the straights and lift early."),
                    _ => format!("We're tight on fuel, minus {rem:.1}. Need some serious lift and coast for a few laps."),
                };
                self.emit(out, "fuel_crit", 1, msg, 35.0, now);
            } else if self.state.fuel_remaining_laps < -0.5 {
                let msg = match self.bag_pick("lift_and_coast", 2) {
                    0 => format!("We need about 50 metres of lift and coast into the heavy braking zones, {drv}."),
                    _ => "Start lifting before the 100-metre board and coast it in. Saves fuel and cools the brakes.".into(),
                };
                self.emit(out, "fuel_low", 1, msg, 45.0, now);
            } else if self.state.current_lap >= 3 && self.state.fuel_remaining_laps >= 1.8 && self.state.fuel_mix == "Standard" {
                let msg = match self.bag_pick("fuel_surplus", 2) {
                    0 => format!("Plenty of fuel in the tank, plus {rem:.1} laps. Feel free to run Rich mix when attacking."),
                    _ => format!("Fuel looking super healthy at plus {rem:.1}, turn it up when you need the punch."),
                };
                self.emit(out, "fuel_rich_push", 3, msg, 120.0, now);
            }
        }

        if features.fuel_ers_alerts && self.state.pit_status == 0 && self.state.speed_kmh >= 120 {
            let drv = self.player_call_name();
            if self.state.ers_percent >= 92.0 && matches!(self.state.ers_mode.as_str(), "None" | "Medium") && self.state.speed_kmh >= 245 && self.state.gap_ahead_sec.is_some_and(|g| g <= 1.8) {
                let msg = match self.bag_pick("ers_straight", 2) {
                    0 => "Battery's loaded, use Overtake down the main straight to close the gap.".into(),
                    _ => format!("Dump the battery on this straight, {drv}, make it stick into Turn 1!"),
                };
                self.emit_paced(out, "ers_deploy_straight", 3, msg, 75.0, 4.0, now);
            } else if self.state.ers_percent >= 92.0 && matches!(self.state.ers_mode.as_str(), "None" | "Medium") && self.state.speed_kmh >= 200 {
                let msg = match self.bag_pick("ers_full", 2) {
                    0 => format!("Battery's topped out at {:.0} percent, don't waste it, deploy Overtake!", self.state.ers_percent),
                    _ => format!("Battery near full at {:.0} percent, {drv}. Use Overtake or Hotlap so you don't clip harvest!", self.state.ers_percent),
                };
                self.emit(out, "ers_full_deploy", 3, msg, 75.0, now);
            } else if self.state.ers_percent <= 12.0 && matches!(self.state.ers_mode.as_str(), "Hotlap" | "Overtake") && self.state.gap_ahead_sec.is_none_or(|g| g > 1.2) && self.state.gap_behind_sec.is_none_or(|g| g > 1.5) {
                let msg = match self.bag_pick("ers_low", 2) {
                    0 => format!("ERS nearly dry at {:.0} percent. Drop to None or Medium for a lap to recharge.", self.state.ers_percent),
                    _ => format!("Battery low at {:.0} percent, drop back to Medium deploy and harvest under braking.", self.state.ers_percent),
                };
                self.emit(out, "ers_low_recharge", 3, msg, 75.0, now);
            } else if self.state.ers_deployed_this_lap_mj >= 3.85 && self.state.sector < 3 {
                self.emit(out, "ers_quota_spent", 3, "Approaching the 4 megajoule lap deploy limit, recharging until the start line.".into(), 90.0, now);
            }
        }

        if features.track_hazards && c.vehicle_fia_flags != self.prev_flag {
            match c.vehicle_fia_flags {
                1 if self.prev_flag == 3 => self.emit(out, "flag_green", 2, "Green flag, track is clear. Back on full pace.".into(), 10.0, now),
                3 => self.emit(out, "flag_yellow", 1, "Yellow flag ahead, no overtaking and watch your speed.".into(), 12.0, now),
                2 => {
                    let msg = if self.state.gap_behind_sec.is_some_and(|g| g <= 1.5) && self.state.rival_behind_name != "-" {
                        format!("Blue flag! {} is lapping right behind you, lift cleanly off the racing line.", self.state.rival_behind_name)
                    } else if self.state.gap_behind_sec.is_some_and(|g| g <= 1.5) {
                        "Blue flag, faster car right behind you! Lift cleanly off the racing line.".into()
                    } else {
                        "Blue flag, let the faster car through.".into()
                    };
                    self.emit(out, "flag_blue", 1, msg, 12.0, now);
                }
                4 => self.emit(out, "flag_red", 0, "Red flag! Session suspended, slow down and return to pit lane.".into(), 15.0, now),
                _ => {}
            }
            self.prev_flag = c.vehicle_fia_flags;
        }
    }

    fn handle_event(
        &mut self,
        pkt: PacketEventData,
        p_idx: u8,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) {
        match (pkt.event_code.as_str(), pkt.details) {
            ("SSTA", _) if features.position_race_updates => {
                let drv = self.player_call_name();
                if self.state.track_name != "-" {
                    self.emit(out, "session_started", 2, format!("Session green, {drv}! Pit wall live at {} for {}.", self.state.track_name, self.state.session_type), 60.0, now);
                }
            }
            ("LGOT", _) if features.position_race_updates => {
                let drv = self.player_call_name();
                let msg = match self.bag_pick("race_start_push", 4) {
                    0 => format!("And we are racing, {drv}! Watch the cold brakes into Turn 1, keep your nose clean."),
                    1 => "Go, go, go! Clean line into the first corner, don't get squeezed on the inside.".into(),
                    2 => format!("Away we go, {drv}! Survive Lap 1, you can't win the race at Turn 1."),
                    _ => "Lights out! Eyes wide open, watch for late lunges on the inside.".into(),
                };
                self.emit(out, "race_start_push", 2, msg, 1200.0, now);
            }
            ("DRSE", _) => self.emit(out, "drse", 2, "DRS is now enabled.".into(), 20.0, now),
            ("DRSD", _) => self.emit(out, "drsd", 2, "DRS disabled by race control.".into(), 20.0, now),
            ("FTLP", EventDetails::FastestLap { vehicle_idx, lap_time }) => {
                let who = self.driver_name_for(vehicle_idx, 0);
                self.fastest_lap_car_idx = Some(vehicle_idx);
                self.state.fastest_lap_driver = who.clone();
                self.state.fastest_lap_time = lap_time;
                self.state.fastest_lap_fmt = fmt_lap_time(lap_time);
                let drv = self.player_call_name();
                let fl_fmt = self.state.fastest_lap_fmt.clone();
                let msg = if vehicle_idx == p_idx {
                    if self.consecutive_purple_s1 && self.state.s2_status == "purple" {
                        format!("Three purples! You're flying, mate! That's the fastest lap of anyone at {fl_fmt}, {drv}!")
                    } else {
                        match self.bag_pick("ftlp_player", 3) {
                            0 => format!("That's the fastest lap of anyone, {drv}! {fl_fmt}, mega drive!"),
                            1 => format!("Purple across the board! {fl_fmt}, fastest lap of anyone in the race so far!"),
                            _ => format!("Absolute rocket ship, {drv}! {fl_fmt} puts you top with the fastest lap of anyone!"),
                        }
                    }
                } else {
                    format!("Fastest lap goes to {who}, {fl_fmt}.")
                };
                self.emit(out, "ftlp", 3, msg, 20.0, now);
            }
            ("RTMT", EventDetails::Retirement { vehicle_idx }) => {
                let who = self.driver_name_for(vehicle_idx, 0);
                if let Some(c) = self.cars.get_mut(vehicle_idx as usize) {
                    c.result_status = "DNF".into();
                }
                if vehicle_idx == p_idx {
                    let drv = self.player_call_name();
                    let msg = match self.bag_pick("dnf_player", 2) {
                        0 => format!("Stop the car, {drv}, stop the car. Session's over, really sorry mate."),
                        _ => format!("That's a retirement, {drv}. Gutted for you, we'll look at what went wrong."),
                    };
                    self.emit(out, "rtmt", 1, msg, 20.0, now);
                } else {
                    self.emit(out, "rtmt", 2, format!("Track update, {who} has retired from the session."), 10.0, now);
                }
            }
            ("RCWN", EventDetails::RaceWinner { vehicle_idx }) => {
                let who = self.driver_name_for(vehicle_idx, 0);
                if vehicle_idx == p_idx {
                    self.emit(out, "rcwn", 1, format!("Get in there, {}! Race winner! Sensational drive!", self.player_call_name()), 30.0, now);
                } else {
                    self.emit(out, "rcwn", 3, format!("{who} takes the race victory."), 30.0, now);
                }
            }
            ("PENA", EventDetails::Penalty { penalty_type, vehicle_idx, time, .. }) if features.rival_pit_penalties => {
                if vehicle_idx != p_idx && (vehicle_idx as usize) < 22 {
                    let rival_pos = self.cars[vehicle_idx as usize].position;
                    let who = self.driver_name_for(vehicle_idx, rival_pos);
                    if penalty_type == 4 && (1..60).contains(&time) {
                        if self.state.position > 0 && rival_pos > 0 && rival_pos < self.state.position && self.state.position - rival_pos <= 3 {
                            self.emit(out, &format!("pena_ahead_{vehicle_idx}_{time}"), 2, format!("Good news, {who} ahead has a {time} second time penalty. Stay within {time} seconds to take the position!"), 10.0, now);
                        } else if rival_pos <= 5 {
                            self.emit(out, &format!("pena_{vehicle_idx}_{time}"), 3, format!("Penalty update: {who} received a {time} second time penalty."), 15.0, now);
                        }
                    } else if matches!(penalty_type, 0 | 1) {
                        self.emit(out, &format!("pena_dt_{vehicle_idx}"), 2, format!("Track update: {who} has a pit lane penalty ({}).", penalty_type_name(penalty_type)), 15.0, now);
                    }
                }
            }
            ("SPTP", EventDetails::SpeedTrap { vehicle_idx, speed }) => {
                let spd = (speed * 10.0).round() / 10.0;
                if spd > self.state.speed_trap_kmh {
                    self.state.speed_trap_kmh = spd;
                    self.state.speed_trap_driver = self.driver_name_for(vehicle_idx, 0);
                    if vehicle_idx == p_idx && features.position_race_updates && spd >= 240.0 {
                        self.emit(out, "speed_trap_record", 3, format!("Session fastest speed trap at {:.0} kilometres per hour, straight-line speed is looking mega!", spd), 90.0, now);
                    }
                }
            }
            ("TMPT", _) => self.emit(out, "tmpt", 2, "Your teammate is pitting this lap, stay out to avoid double-stacking.".into(), 20.0, now),
            ("CHQF", _) => {
                self.chequered_flag_seen = true;
                let drv = self.player_call_name();
                let pos = self.state.position;
                let grid = self.state.grid_position;
                let trk = self.state.track_name.clone();
                let big_recovery = grid > pos && (grid - pos) >= 4;
                let msg = match pos {
                    1 => match self.bag_pick("chqf_win", 3) {
                        0 => format!("YES! P1, {drv}! What a drive! Absolute masterclass from lights to flag!"),
                        1 => format!("Chequered flag, P1! You've won at {trk}, {drv}! Unbelievable job today!"),
                        _ => format!("Take a bow, {drv}! Race winner! Every single lap was perfection."),
                    },
                    2 | 3 if big_recovery => format!("P{pos}! Podium, {drv}! From P{grid} to P{pos}, what a recovery! Champagne time!"),
                    2 | 3 => match self.bag_pick("chqf_pod", 2) {
                        0 => format!("P{pos} at the flag! Champagne time, {drv}! Brilliant podium, the whole garage is cheering!"),
                        _ => format!("Get in! P{pos} on the podium! Mega effort all race long, bring her home to parc ferme."),
                    },
                    4..=10 if big_recovery => format!("From P{grid} to P{pos}, {drv}! What a recovery, solid haul of points for the team!"),
                    4..=10 => match self.bag_pick("chqf_pts", 2) {
                        0 => format!("Solid P{pos} at the flag, {drv}. Great haul of points for the team, well managed."),
                        _ => format!("Chequered flag, P{pos}. Tough race out there, really clean drive to bring points home."),
                    },
                    _ if big_recovery => format!("From P{grid} to P{pos}, {drv}. What a recovery fight out there! Bring it home cleanly."),
                    _ => match self.bag_pick("chqf_out", 2) {
                        0 => format!("P{pos} at the line, {drv}. Tough afternoon, we'll debrief the data and come back stronger."),
                        _ => format!("That's the flag, P{pos}. Thanks for keeping it clean to the end, mate."),
                    },
                };
                self.emit(out, "chqf", 1, msg, 30.0, now);
            }
            _ => {}
        }
    }

    fn emit_session_and_driver_lifecycle_audio(
        &mut self,
        driver_status: u8,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) {
        if !features.position_race_updates {
            self.prev_driver_status = driver_status;
            return;
        }
        let drv = self.player_call_name();

        if !self.session_greeted && self.state.track_name != "-" && self.state.session_type != "-" && self.state.position > 0 {
            self.session_greeted = true;
            let msg = if self.state.is_race_session && self.state.total_laps > 0 {
                format!(
                    "Radio check, loud and clear, {drv}. Pit Wall live at {}, {} laps, starting P{}. Track {} degrees, {}. Stay cool.",
                    self.state.track_name, self.state.total_laps, self.state.position, self.state.track_temp_c, self.state.rain_forecast
                )
            } else {
                format!(
                    "Radio check, loud and clear, {drv}. Pit Wall online for {} at {}. Track {} degrees, {}.",
                    self.state.session_type, self.state.track_name, self.state.track_temp_c, self.state.rain_forecast
                )
            };
            self.emit(out, "session_briefing", 3, msg, 600.0, now);
        }

        if self.state.is_race_session && self.state.current_lap == 0 && self.state.speed_kmh == 0 && self.state.safety_car == "Normal" && self.state.position > 0 {
            let msg = match self.bag_pick("grid_walk", 2) {
                0 => "Cars forming up on the grid. Clutch bite point set, rev target ready, eyes on the red lights.".into(),
                _ => format!("Final cars lining up at the back. Deep breath, {drv}, wait for the five red lights."),
            };
            self.emit_paced(out, "grid_walk_countdown", 2, msg, 180.0, 4.0, now);
        }

        if self.state.safety_car == "Formation Lap" && self.state.track_length_m > 500 && self.state.lap_distance_m >= (self.state.track_length_m as f32) * 0.55 {
            self.emit(out, "formation_warmup", 3, format!("Clutch is good, {drv}. Finish warming those tyres and brakes, eyes on the lights shortly."), 90.0, now);
        }

        if self.state.is_race_session && !self.lap1_settle_done && self.state.current_lap == 1 && self.state.track_length_m > 500 && self.state.lap_distance_m >= (self.state.track_length_m as f32) * 0.55 && self.state.pit_status == 0 && self.state.position > 0 {
            self.lap1_settle_done = true;
            let grid = self.state.grid_position;
            let pos = self.state.position;
            let msg = if grid > pos && grid - pos >= 2 {
                format!("Mega start, {drv}! P{pos} already, up {} places! Keep it smooth through Sector 3.", grid - pos)
            } else if pos > grid && grid > 0 && pos - grid >= 2 {
                format!("Not the best getaway, {drv}, sitting P{pos}. Plenty of time, stay calm and we'll race back through.")
            } else {
                format!("Clean opening lap, {drv}, settled in P{pos}. Keep out of trouble until DRS activates.")
            };
            self.emit(out, "lap1_settle", 3, msg, 300.0, now);
        }

        if !self.state.is_race_session && self.state.session_time_left_sec > 0 {
            let rem = self.state.session_time_left_sec;
            if (110..=125).contains(&rem) {
                self.emit(out, "quali_countdown_2m", 2, format!("Two minutes left in {}, {drv}, currently P{}.", self.state.session_type, self.state.position), 120.0, now);
            } else if (45..=58).contains(&rem) {
                self.emit(out, "quali_countdown_1m", 2, format!("Under one minute remaining in {}, cross the line before the flag!", self.state.session_type), 120.0, now);
            }
        }

        if !self.state.is_race_session && self.state.pit_status == 0 {
            let tl = self.state.track_length_m as f32;
            if driver_status == 3 && self.prev_driver_status != 3 {
                let tyre = if self.state.tyre_compound != "-" { self.state.tyre_compound.clone() } else { "fresh".into() };
                self.emit(out, "quali_outlap_released", 3, format!("Released for an out lap on {tyre} tyres, {drv}. Watch traffic and warm front grip cleanly."), 45.0, now);
            } else if driver_status == 3 && tl > 500.0 && self.state.lap_distance_m >= tl * 0.84 {
                self.emit(out, "quali_final_corner_arm", 2, format!("Approaching the final corner {drv}, switch battery to Hotlap and push exit speed for your flying lap!"), 50.0, now);
            } else if driver_status == 2 && self.prev_driver_status == 1 && self.state.last_lap_time > 15.0 {
                self.emit(out, "inlap_cooldown", 3, format!("In lap, {drv}, currently P{} with {}. Harvest battery and cool the tyres.", self.state.position, self.state.best_lap_fmt), 45.0, now);
            }
        }

        self.prev_driver_status = driver_status;
    }

    fn emit_position_band_audio(
        &mut self,
        ahead_idx: Option<usize>,
        behind_idx: Option<usize>,
        features: &FeatureToggles,
        out: &mut Vec<RadioEvent>,
        now: f64,
    ) {
        if !features.position_race_updates || !self.state.is_race_session || self.state.pit_status != 0 || self.state.position == 0 {
            return;
        }
        let pos = self.state.position;
        let lap = self.state.current_lap;
        if lap < 2 {
            return;
        }
        let drv = self.player_call_name();

        // DRS Open real-time slipstream battle cue (kept distinct from drs_attack_ahead/closing)
        if self.state.drs_active && self.state.speed_kmh >= 210 && self.state.safety_car == "Normal" && self.state.gap_ahead_sec.is_some_and(|g| g <= 1.0) && self.advised_overtake_kind != "attack" {
            self.emit(out, "drs_active_cue", 2, format!("DRS wide open on {}, slipstream pulling nicely!", self.state.rival_ahead_name), 35.0, now);
        }

        // Teammate close-battle awareness
        if ahead_idx.is_some_and(|ai| self.cars[ai].is_teammate) && self.state.gap_ahead_sec.is_some_and(|g| g <= 1.2) {
            self.emit(out, "teammate_close_ahead", 2, format!("Teammate {} ahead at {:.1} seconds, keep any move super clean.", self.state.rival_ahead_name, self.state.gap_ahead_sec.unwrap()), 90.0, now);
        } else if behind_idx.is_some_and(|bi| self.cars[bi].is_teammate) && self.state.gap_behind_sec.is_some_and(|g| g <= 1.2) {
            self.emit(out, "teammate_close_behind", 2, format!("Teammate {} right behind, race clean and protect both cars.", self.state.rival_behind_name), 90.0, now);
        }

        // Grid Climb Milestone (+4 places or more from grid)
        if self.state.grid_position > pos && self.state.grid_position - pos >= 4 {
            let gain = self.state.grid_position - pos;
            self.emit(out, "grid_gain_milestone", 3, format!("Up {gain} places from P{} to P{pos}, mega drive today {drv}!", self.state.grid_position), 180.0, now);
        }

        // Position-Band Context Updates covering EVERY position P1..P22!
        let gap_a = self.state.gap_ahead_sec;
        let gap_b = self.state.gap_behind_sec;
        let tyre = if self.state.tyre_compound != "-" { self.state.tyre_compound.clone() } else { "current".into() };

        match pos {
            1 => {
                if gap_b.is_some_and(|g| g <= 1.2) && self.state.closing_behind_sps <= -0.10 {
                    self.emit(out, "pos_p1_defend", 2, format!("Leading P1 under pressure from {} at {:.1} seconds, {drv}! Protect the inside into braking.", self.state.rival_behind_name, gap_b.unwrap()), 55.0, now);
                } else if lap >= 3 && gap_b.is_some_and(|g| g >= 3.2) {
                    self.emit(out, "pos_p1_control", 3, format!("Controlling this race from P1, {drv}! Lead over {} is {:.1} seconds, manage the {tyre}s smoothly.", self.state.rival_behind_name, gap_b.unwrap()), 95.0, now);
                }
            }
            2 => {
                if gap_a.is_some_and(|g| g <= 2.4) {
                    self.emit(out, "pos_p2_hunt_lead", 2, format!("Running P2 chasing {} for the race lead at {:.1} seconds, {drv}! Clean exits, bring us P1!", self.state.rival_ahead_name, gap_a.unwrap()), 65.0, now);
                }
            }
            3 => {
                if gap_b.is_some_and(|g| g <= 2.5) {
                    self.emit(out, "pos_p3_podium_hold", 3, format!("Holding a P3 podium spot, {drv}, {} in P4 is {:.1} seconds behind. Keep it smooth.", self.state.rival_behind_name, gap_b.unwrap()), 75.0, now);
                }
            }
            4..=9 => {
                if gap_a.is_some_and(|g| g <= 1.8) && self.state.closing_ahead_sps >= 0.15 && lap >= 3 {
                    self.emit(out, "pos_points_climb", 3, format!("Strong points pace in P{pos}, {drv}, reeling in {} for P{} at {:.1} seconds.", self.state.rival_ahead_name, pos - 1, gap_a.unwrap()), 85.0, now);
                }
            }
            10 => {
                if gap_b.is_some_and(|g| g <= 2.2) && lap >= 3 {
                    self.emit(out, "pos_p10_bubble", 2, format!("In P10 holding the final point, {drv}! {} is {:.1} seconds behind, defend cleanly!", self.state.rival_behind_name, gap_b.unwrap()), 75.0, now);
                }
            }
            11 => {
                if gap_a.is_some_and(|g| g <= 2.8) {
                    self.emit(out, "pos_p11_points_knock", 2, format!("P11 right on the edge of the points, {drv}! {} in P10 is {:.1} seconds ahead, hunt him down!", self.state.rival_ahead_name, gap_a.unwrap()), 65.0, now);
                }
            }
            12..=15 => {
                if lap >= 3 {
                    let ahead_txt = gap_a.map(|g| format!("{} is {g:.1} seconds ahead", self.state.rival_ahead_name)).unwrap_or_else(|| "clear track ahead".into());
                    self.emit(out, "pos_midfield_push", 3, format!("Currently P{pos}, {drv}, points are still on. {ahead_txt}, stay disciplined and build pace."), 95.0, now);
                }
            }
            _ => {
                // P16..P22 Recovery / Clean Air Undercut Push
                let msg = if self.state.pit_stops >= 1 || gap_a.is_none_or(|g| g > 2.5) {
                    format!("Running in clean air down in P{pos}, {drv}. Push at Quali pace on these {tyre}s for the undercut!")
                } else {
                    format!("Fighting back in P{pos}, {drv}, {} is {:.1} seconds ahead. Pick them off cleanly!", self.state.rival_ahead_name, gap_a.unwrap())
                };
                self.emit(out, "pos_recovery_push", 3, msg, 95.0, now);
            }
        }
    }

    fn handle_final_classification(&mut self, pkt: PacketFinalClassificationData) {
        let mut rows = Vec::new();
        for (i, fc) in pkt.classification_data.iter().enumerate().take((pkt.num_cars as usize).min(22)) {
            if fc.position == 0 {
                continue;
            }
            let stints: Vec<&'static str> = fc.tyre_stints_visual.iter().take((fc.num_tyre_stints as usize).min(8)).map(|&v| visual_compound_name(v)).filter(|s| !s.is_empty()).collect();
            rows.push(serde_json::json!({
                "position": fc.position,
                "name": self.driver_name_for(i as u8, fc.position),
                "points": fc.points,
                "laps": fc.num_laps,
                "pit_stops": fc.num_pit_stops,
                "penalties_sec": fc.penalties_time,
                "best_lap_fmt": fmt_lap_time(fc.best_lap_time),
                "result_status": result_status_name(fc.result_status),
                "stints": stints,
            }));
        }
        rows.sort_by_key(|r| r["position"].as_u64().unwrap_or(99));
        self.state.final_classification = rows;
        self.class_ver = self.class_ver.wrapping_add(1);
    }

    fn handle_lobby_info(&mut self, pkt: PacketLobbyInfoData) {
        let mut rows = Vec::new();
        for (i, lp) in pkt.lobby_players.iter().enumerate().take((pkt.num_players as usize).min(22)) {
            let ready = match lp.ready_status {
                1 => "Ready",
                2 => "Spectating",
                _ => "Not Ready",
            };
            let nm = if lp.name.is_empty() { format!("Player #{}", i + 1) } else { lp.name.clone() };
            rows.push(serde_json::json!({
                "name": nm,
                "team": team_name(lp.team_id),
                "ai": lp.ai_controlled != 0,
                "ready_status": ready,
            }));
        }
        self.state.lobby_players = rows;
        self.class_ver = self.class_ver.wrapping_add(1);
    }

    fn recompute_strategy(&mut self) {
        let s = &mut self.state;
        if self.stint_wear_history.len() >= 2 {
            let first = *self.stint_wear_history.iter().next().unwrap().1;
            let fk = *self.stint_wear_history.keys().next().unwrap();
            let last = *self.stint_wear_history.iter().next_back().unwrap().1;
            let lk = *self.stint_wear_history.keys().next_back().unwrap();
            let dl = (lk - fk).max(1) as f32;
            if last - first > 0.1 {
                s.wear_per_lap_pct = ((last - first) / dl * 100.0).round() / 100.0;
            }
        } else if s.tyre_age_laps >= 1 && s.max_tyre_wear > 1.0 {
            let frac = if s.track_length_m > 1000 && s.lap_distance_m > 0.0 {
                (s.lap_distance_m / s.track_length_m as f32).clamp(0.0, 0.99)
            } else {
                0.0
            };
            let eff = (s.tyre_age_laps as f32 + frac).max(1.0);
            s.wear_per_lap_pct = ((s.max_tyre_wear / eff) * 100.0).round() / 100.0;
        }
        s.est_tyre_laps_left = if s.wear_per_lap_pct > 0.1 {
            Some((((70.0 - s.max_tyre_wear).max(0.0) / s.wear_per_lap_pct) * 10.0).round() / 10.0)
        } else {
            None
        };
        let laps_left = if s.total_laps > 0 { s.total_laps.saturating_sub(s.current_lap) } else { 0 };
        s.next_compound_advice = if self.raw_weather >= 4 {
            "Full Wet"
        } else if self.raw_weather == 3 || self.rain_eta_min.is_some_and(|m| m <= 8) {
            "Intermediate"
        } else if laps_left <= 13 {
            "Soft"
        } else if laps_left <= 25 {
            "Medium"
        } else {
            "Hard"
        }
        .into();

        s.pit_window_advice = if s.puncture_detected {
            format!("EMERGENCY PUNCTURE -> BOX NOW for {}s!", s.next_compound_advice)
        } else if !s.is_race_session {
            if s.session_time_left_sec > 0 {
                let min_needed = if s.best_lap_time > 30.0 { s.best_lap_time } else { 90.0 } + 25.0;
                let note = if s.session_time_left_sec as f32 > min_needed { "time for 1 more flying lap" } else { "tight for an out-lap" };
                format!("{}: {} left ({note})", s.session_type, s.session_time_left_fmt)
            } else {
                format!("{} mode: push for lap time & tyre temps", s.session_type)
            }
        } else if matches!(s.safety_car.as_str(), "Safety Car" | "Virtual Safety Car") && s.max_tyre_wear >= 28.0 {
            format!("BOX THIS LAP for {}s (cheap stop under SC/VSC!)", s.next_compound_advice)
        } else if s.front_left_wing_dmg.max(s.front_right_wing_dmg) >= 35 {
            "BOX THIS LAP (Heavy front wing damage + fresh tyres)".into()
        } else if let Some(life) = s.est_tyre_laps_left {
            if laps_left > 0 && life <= 2.0 && laps_left > 2 {
                format!("Pit Window OPEN -> box for {}s (~{life:.1}L left)", s.next_compound_advice)
            } else if laps_left > 0 && life >= laps_left as f32 + 1.0 {
                format!("Stay out to flag (~{life:.1}L tyre life, {laps_left}L rem)")
            } else if laps_left > 0 {
                let target = (s.current_lap + life.max(1.0) as u8).min(s.total_laps.saturating_sub(1));
                format!("Target Pit Lap {target} onto {}s", s.next_compound_advice)
            } else {
                "Stay out, tyres stable".into()
            }
        } else if s.max_tyre_wear >= 60.0 {
            format!("Tyres fading, ready pit window for {}s", s.next_compound_advice)
        } else {
            "Stay out, tyres and car balance look solid".into()
        };

        if !s.is_race_session {
            s.pit_rejoin_advice = "Practice/Quali pit box (no race positions lost)".into();
            s.pit_rejoin_track_frac = None;
        } else if s.position == 0 || s.leaderboard.is_empty() {
            s.pit_rejoin_advice = "Waiting for race timing gaps".into();
            s.pit_rejoin_track_frac = None;
        } else {
            let pit_loss = if matches!(s.safety_car.as_str(), "Safety Car" | "Virtual Safety Car") {
                12.5_f32
            } else {
                21.5_f32
            };
            let tl = s.track_length_m as f32;
            s.pit_rejoin_track_frac = if tl > 500.0 && s.pit_status == 0 {
                let rejoin_dist = (s.lap_distance_m - pit_loss * self.ref_lap_speed_ms.max(40.0)).rem_euclid(tl);
                Some(((rejoin_dist / tl) * 1000.0).round() / 1000.0)
            } else {
                None
            };
            let mut cars_ahead_on_rejoin = 0u8;
            let mut behind_target: Option<(u8, String, f32)> = None;
            for r in &s.leaderboard {
                if r.is_player || matches!(r.result_status.as_str(), "DNF" | "DSQ") || r.position == 0 {
                    continue;
                }
                if let Some(g) = r.gap_to_player_sec {
                    if g < 0.0 || g < pit_loss {
                        cars_ahead_on_rejoin = cars_ahead_on_rejoin.saturating_add(1);
                    } else if behind_target.as_ref().is_none_or(|(_, _, cur_m)| (g - pit_loss) < *cur_m) {
                        behind_target = Some((r.position, r.name.clone(), g - pit_loss));
                    }
                } else if r.position < s.position {
                    cars_ahead_on_rejoin = cars_ahead_on_rejoin.saturating_add(1);
                }
            }
            let rejoin_p = cars_ahead_on_rejoin.saturating_add(1);
            s.pit_rejoin_advice = match behind_target {
                Some((_, nm, margin)) => format!("Rejoin ~P{rejoin_p} ({pit_loss:.1}s loss, +{margin:.1}s clear of {nm})"),
                None => format!("Rejoin ~P{rejoin_p} ({pit_loss:.1}s pit loss)"),
            };
        }

        s.fuel_advice = if s.fuel_remaining_laps < -0.3 {
            format!("Mix to Lean and lift & coast ({:.1} laps deficit)", s.fuel_remaining_laps.abs())
        } else if s.fuel_remaining_laps >= 1.5 {
            format!("Switch to Rich to push pace (+{:.1} laps surplus)", s.fuel_remaining_laps)
        } else {
            format!("Hold Standard mix ({:+.1} laps margin)", s.fuel_remaining_laps)
        };

        s.ers_advice = if s.ers_lap_allowance_left_mj <= 0.35 {
            format!("Lap ERS deploy quota nearly spent ({:.2} MJ left), harvest to line", s.ers_lap_allowance_left_mj)
        } else if s.ers_percent >= 80.0 && s.gap_ahead_sec.is_some_and(|g| g <= 1.5) {
            format!("Use Overtake to attack {} (ERS {:.0}%, {:.1} MJ left)", s.rival_ahead_name, s.ers_percent, s.ers_lap_allowance_left_mj)
        } else {
            format!("Hold {} ({:.1} MJ lap quota left)", s.ers_mode, s.ers_lap_allowance_left_mj)
        };

        let front_avg = (s.tyres_wear[2] + s.tyres_wear[3]) / 2.0;
        let rear_avg = (s.tyres_wear[0] + s.tyres_wear[1]) / 2.0;
        let max_brk = *s.brakes_temp.iter().max().unwrap_or(&0);
        let bias = if s.brake_bias_pct > 0 { s.brake_bias_pct } else { 54 };
        s.setup_balance_advice = if max_brk >= 850 {
            format!("Brakes hot ({max_brk}C): brake earlier and bleed peak pressure")
        } else if front_avg - rear_avg >= 8.0 {
            format!("Fronts wearing quicker: shift Brake Bias rearward to {}%", bias.saturating_sub(2).max(50))
        } else if rear_avg - front_avg >= 8.0 {
            format!("Rears wearing quicker: smooth throttle exits & Bias to {}%", (bias + 1).min(62))
        } else {
            "Tyre balance, brake bias, and core temps in ideal window".into()
        };

        s.overtake_advice = if !s.is_race_session {
            if s.quali_traffic_alert != "-" { s.quali_traffic_alert.clone() } else { s.weakest_sector_advice.clone() }
        } else if s.safety_car != "Normal" {
            format!("HOLD POSITION: No overtaking under {} (keep delta positive)", s.safety_car)
        } else if self.prev_flag == 3 || s.hazard_alert.starts_with("Yellow Flag") {
            "HOLD POSITION: Yellow flag ahead, strictly NO overtaking".into()
        } else if s.puncture_detected || s.front_left_wing_dmg.max(s.front_right_wing_dmg) >= 30 {
            "DO NOT LUNGE: Car damage present, protect aero until box".into()
        } else if s.gap_ahead_sec.is_some_and(|g| g <= 1.1) {
            if s.fuel_remaining_laps < -0.35 {
                format!("HOLD & SAVE FUEL (-{:.1}L): tow {} and pass only with easy DRS", s.fuel_remaining_laps.abs(), s.rival_ahead_name)
            } else if s.rival_ahead_penalties >= 3 {
                format!("PRESSURE SMARTLY: {} carries +{}s penalty, stay within {:.1}s", s.rival_ahead_name, s.rival_ahead_penalties, s.gap_ahead_sec.unwrap())
            } else {
                format!("GREEN LIGHT: Attack {} ({:.1}s, {}% ERS) on the straight", s.rival_ahead_name, s.gap_ahead_sec.unwrap(), s.ers_percent.round() as u8)
            }
        } else if s.gap_behind_sec.is_some_and(|g| g <= 1.0) {
            format!("DEFEND INSIDE: {} ({:.1}s) inside DRS behind", s.rival_behind_name, s.gap_behind_sec.unwrap())
        } else {
            "Clean air ahead, hit your apexes and build the gap".into()
        };

        s.recommendations = vec![
            format!("Pit Strategy: {}", s.pit_window_advice),
            format!("Overtake: {}", s.overtake_advice),
            format!("Fuel: {}", s.fuel_advice),
            format!("ERS: {}", s.ers_advice),
            format!("Balance: {}", s.setup_balance_advice),
        ];
    }

    fn reset_aero_accumulators(&mut self) {
        self.aero_hs_ema = 0.0;
        self.aero_ls_ema = 0.0;
        self.aero_hs_samples = 0;
        self.aero_ls_samples = 0;
        self.aero_straight_max = 0;
        self.aero_drs_max = 0;
        self.aero_bottoming_events = 0;
        self.last_bottoming_at = 0.0;
        self.state.programme.aero = AeroBalanceSnapshot::default();
    }

    fn recompute_aero_verdict(&mut self) {
        let s = &mut self.state;
        let hs = (self.aero_hs_ema * 10.0).round() / 10.0;
        let ls = (self.aero_ls_ema * 10.0).round() / 10.0;
        let wing_dmg = s
            .front_left_wing_dmg
            .max(s.front_right_wing_dmg)
            .max(s.rear_wing_dmg);
        let fw = s.car_setup.front_wing;
        let rw = s.car_setup.rear_wing;
        let has_setup = s.car_setup.has_setup;

        let (verdict, wing_advice) = if wing_dmg >= 5 {
            (
                "Wing Damaged".to_string(),
                format!("Aero reading paused ({wing_dmg}% wing damage): repair before adjusting wings"),
            )
        } else if self.aero_hs_samples < 12 && self.aero_ls_samples < 12 {
            (
                "Collecting Data".to_string(),
                "Drive flying corners (HS >=165 km/h & LS <165 km/h) to evaluate wing balance".to_string(),
            )
        } else if self.aero_hs_samples >= 12 && hs <= -14.0 {
            let adv = if has_setup {
                if fw < 11 {
                    format!("High-speed understeer: +1 Front Wing ({fw} -> {}) or -1 Rear Wing ({rw} -> {})", fw + 1, rw.saturating_sub(1).max(1))
                } else {
                    format!("High-speed understeer: Front Wing maxed ({fw}), try -1 Rear Wing ({rw} -> {})", rw.saturating_sub(1).max(1))
                }
            } else {
                "High-speed understeer: increase Front Wing +1 or trim Rear Wing -1".to_string()
            };
            ("High-Speed Understeer".to_string(), adv)
        } else if self.aero_hs_samples >= 12 && hs >= 14.0 {
            let adv = if has_setup {
                if rw < 11 {
                    format!("High-speed oversteer: +1 Rear Wing ({rw} -> {}) or -1 Front Wing ({fw} -> {})", rw + 1, fw.saturating_sub(1).max(1))
                } else {
                    format!("High-speed oversteer: Rear Wing maxed ({rw}), try -1 Front Wing ({fw} -> {})", fw.saturating_sub(1).max(1))
                }
            } else {
                "High-speed oversteer: increase Rear Wing +1 or trim Front Wing -1".to_string()
            };
            ("High-Speed Oversteer".to_string(), adv)
        } else if self.aero_ls_samples >= 12 && ls <= -18.0 {
            (
                "Low-Speed Understeer".to_string(),
                "High-speed aero balanced; for slow apexes +1 Front Wing, soften Front ARB, or lower Off-Diff".to_string(),
            )
        } else if self.aero_ls_samples >= 12 && ls >= 18.0 {
            (
                "Low-Speed Oversteer".to_string(),
                "High-speed aero balanced; for slow exits soften Rear ARB or lower On-Throttle Diff".to_string(),
            )
        } else {
            let adv = if has_setup {
                format!(
                    "FW {fw} / RW {rw} balanced. Trim -1/-1 if losing speed on straights, or +1/+1 for more corner load"
                )
            } else {
                "Aero balance neutral across high-speed and medium corners".to_string()
            };
            ("Aero Balanced".to_string(), adv)
        };

        let bottom_note = if self.aero_bottoming_events >= 3 && wing_dmg < 5 {
            format!(" | {}x bottoming spikes (raise ride height +1)", self.aero_bottoming_events)
        } else {
            String::new()
        };

        s.programme.aero = AeroBalanceSnapshot {
            high_speed_samples: self.aero_hs_samples,
            low_speed_samples: self.aero_ls_samples,
            high_speed_balance: hs,
            low_speed_balance: ls,
            verdict,
            wing_advice: format!("{wing_advice}{bottom_note}"),
            straight_max_kmh: self.aero_straight_max,
            drs_max_kmh: self.aero_drs_max,
            bottoming_events: self.aero_bottoming_events,
        };
    }

    fn record_completed_lap_programme(&mut self, is_new: bool, completed_lap_num: u8, last_lap_time: f32) {
        if !is_new || last_lap_time <= 12.0 {
            if self.state.fuel_in_tank_kg > 0.1 {
                self.prev_lap_start_fuel = Some(self.state.fuel_in_tank_kg);
            }
            if self.state.pit_status == 0 {
                self.prev_lap_start_wear = Some(self.state.tyres_wear);
            }
            return;
        }

        let mut lap_fuel_burn: Option<f32> = None;
        if self.state.fuel_in_tank_kg > 0.0 {
            if let Some(prev_f) = self.prev_lap_start_fuel {
                let burned = prev_f - self.state.fuel_in_tank_kg;
                if (0.05..=12.0).contains(&burned) {
                    let b = (burned * 100.0).round() / 100.0;
                    lap_fuel_burn = Some(b);
                    self.fuel_lap_burns.push(b);
                }
            }
            self.prev_lap_start_fuel = Some(self.state.fuel_in_tank_kg);
        }

        if let Some(prev_w) = self.prev_lap_start_wear {
            let mut dw = [0.0_f32; 4];
            let mut valid_delta = true;
            for i in 0..4 {
                let d = self.state.tyres_wear[i] - prev_w[i];
                if !(0.0..=28.0).contains(&d) {
                    valid_delta = false;
                    break;
                }
                dw[i] = d;
            }
            if valid_delta && dw.iter().any(|&v| v > 0.05) {
                self.wheel_wear_deltas.push(dw);
            }
        }
        self.prev_lap_start_wear = Some(self.state.tyres_wear);

        let peak_t = if self.stint_peak_inner_c > 0 {
            self.stint_peak_inner_c
        } else {
            *self.state.tyres_inner_temp.iter().max().unwrap_or(&0)
        };
        self.stint_peak_inner_c = 0;

        self.state.programme.stint.laps.push(StintLapPoint {
            lap_num: completed_lap_num,
            lap_time_sec: (last_lap_time * 1000.0).round() / 1000.0,
            lap_time_fmt: fmt_lap_time(last_lap_time),
            max_wear_pct: (self.state.max_tyre_wear * 10.0).round() / 10.0,
            peak_inner_temp_c: peak_t,
            fuel_burn_kg: lap_fuel_burn,
            invalid: self.prev_player_lap_invalid,
        });
        while self.state.programme.stint.laps.len() > 20 {
            self.state.programme.stint.laps.remove(0);
        }
        self.programme_ver = self.programme_ver.wrapping_add(1);
        self.recompute_programme_metrics();
    }

    fn recompute_programme_metrics(&mut self) {
        let s = &mut self.state;

        // 1. Tyre Endurance
        let mut wheel_rates = [0.0_f32; 4];
        if !self.wheel_wear_deltas.is_empty() {
            let n = self.wheel_wear_deltas.len() as f32;
            for d in &self.wheel_wear_deltas {
                for i in 0..4 {
                    wheel_rates[i] += d[i];
                }
            }
            for w in &mut wheel_rates {
                *w = ((*w / n) * 100.0).round() / 100.0;
            }
        } else if s.tyre_age_laps >= 1 && s.max_tyre_wear > 0.5 {
            let age = s.tyre_age_laps as f32;
            for i in 0..4 {
                wheel_rates[i] = ((s.tyres_wear[i] / age) * 100.0).round() / 100.0;
            }
        }
        let rear_rate = (((wheel_rates[0] + wheel_rates[1]) * 0.5) * 100.0).round() / 100.0;
        let front_rate = (((wheel_rates[2] + wheel_rates[3]) * 0.5) * 100.0).round() / 100.0;
        let max_rate = wheel_rates.into_iter().fold(0.0_f32, f32::max).max(s.wear_per_lap_pct);
        let proj_stint = if max_rate > 0.1 {
            Some(((70.0 / max_rate) * 10.0).round() / 10.0)
        } else {
            None
        };

        let avg_in = s.tyres_inner_temp.iter().map(|&v| v as f32).sum::<f32>() / 4.0;
        let comp = s.tyre_compound.to_ascii_lowercase();
        let (tmin, tmax) = if comp.contains("inter") {
            (65.0, 88.0)
        } else if comp.contains("wet") {
            (55.0, 78.0)
        } else if comp.contains("soft") {
            (85.0, 102.0)
        } else if comp.contains("hard") {
            (95.0, 110.0)
        } else {
            (90.0, 105.0)
        };
        let temp_window_status = if avg_in <= 10.0 {
            "-".into()
        } else if avg_in < tmin - 6.0 {
            "Cold".into()
        } else if avg_in > tmax + 4.0 {
            "Overheating".into()
        } else if avg_in > tmax {
            "Hot".into()
        } else {
            "Optimal".into()
        };

        let endurance_advice = if max_rate <= 0.1 {
            "Complete 1 flying lap to measure per-tyre wear rate".into()
        } else if front_rate - rear_rate >= 0.45 {
            format!(
                "Front-limited ({front_rate:.2}%/L vs {rear_rate:.2}%/L rear): ease turn-in & shift brake bias rearward; ~{:.1}L stint life",
                proj_stint.unwrap_or(0.0)
            )
        } else if rear_rate - front_rate >= 0.45 {
            format!(
                "Rear-limited ({rear_rate:.2}%/L vs {front_rate:.2}%/L front): smooth throttle exits; ~{:.1}L stint life",
                proj_stint.unwrap_or(0.0)
            )
        } else {
            format!(
                "Balanced wear ({front_rate:.2}%/L F / {rear_rate:.2}%/L R, {temp_window_status} window): ~{:.1}L total stint to 70% cliff",
                proj_stint.unwrap_or(0.0)
            )
        };

        s.programme.tyre_endurance = TyreEnduranceSnapshot {
            front_wear_per_lap: front_rate,
            rear_wear_per_lap: rear_rate,
            wheel_wear_per_lap: wheel_rates,
            projected_stint_laps: proj_stint,
            temp_window_status,
            endurance_advice,
        };

        // 2. Fuel Per Lap Analysis
        let last_burn = self.fuel_lap_burns.last().copied();
        let avg_burn = if !self.fuel_lap_burns.is_empty() {
            let sum: f32 = self.fuel_lap_burns.iter().sum();
            Some(((sum / self.fuel_lap_burns.len() as f32) * 100.0).round() / 100.0)
        } else {
            s.fuel_burn_per_lap_kg
        };
        let min_burn = self.fuel_lap_burns.iter().copied().reduce(f32::min);
        let max_burn = self.fuel_lap_burns.iter().copied().reduce(f32::max);
        let est_25 = avg_burn.map(|b| ((b * 15.0 + 0.5) * 10.0).round() / 10.0);
        let est_50 = avg_burn.map(|b| ((b * 29.0 + 0.6) * 10.0).round() / 10.0);
        let est_sess = if s.total_laps > 0 {
            avg_burn.map(|b| ((b * s.total_laps as f32 + 0.5) * 10.0).round() / 10.0)
        } else {
            None
        };
        let fuel_test_advice = match avg_burn {
            Some(avg) => format!(
                "Burning {avg:.2} kg/lap in {} mix. Load ~{:.1} kg (15L) / ~{:.1} kg (29L) with safety margin",
                s.fuel_mix,
                est_25.unwrap_or(avg * 15.0),
                est_50.unwrap_or(avg * 29.0)
            ),
            None => "Complete 1 full lap to measure exact kg/lap fuel burn".into(),
        };
        s.programme.fuel_analysis = FuelAnalysisSnapshot {
            last_lap_burn_kg: last_burn,
            avg_burn_per_lap_kg: avg_burn,
            min_burn_kg: min_burn,
            max_burn_kg: max_burn,
            est_race_fuel_25_kg: est_25,
            est_race_fuel_50_kg: est_50,
            est_session_fuel_kg: est_sess,
            fuel_test_advice,
        };

        // 3. 1-Stint Optimization
        let clean_laps: Vec<&StintLapPoint> = s
            .programme
            .stint
            .laps
            .iter()
            .filter(|l| !l.invalid && l.lap_time_sec > 20.0)
            .collect();
        let min_lap_t = clean_laps.iter().map(|l| l.lap_time_sec).reduce(f32::min);
        let filtered: Vec<&StintLapPoint> = match min_lap_t {
            Some(best) => clean_laps
                .into_iter()
                .filter(|l| l.lap_time_sec <= best * 1.18)
                .collect(),
            None => Vec::new(),
        };
        let (pace_deg, spread_ms) = if filtered.len() >= 2 {
            let first = filtered.first().unwrap().lap_time_sec;
            let last = filtered.last().unwrap().lap_time_sec;
            let span = (filtered.len() - 1) as f32;
            let deg = (((last - first) / span) * 1000.0).round() / 1000.0;
            let min_t = filtered.iter().map(|l| l.lap_time_sec).reduce(f32::min).unwrap_or(first);
            let max_t = filtered.iter().map(|l| l.lap_time_sec).reduce(f32::max).unwrap_or(first);
            let spr = ((max_t - min_t) * 1000.0).round().max(0.0) as u32;
            (Some(deg), Some(spr))
        } else {
            (None, None)
        };
        let opt_laps = proj_stint.map(|l| l.floor().clamp(1.0, 99.0) as u8);
        let stint_advice = match (pace_deg, opt_laps) {
            (Some(deg), Some(opt)) if deg > 0.18 => format!(
                "Pace dropping +{deg:.3}s/lap; optimal 1-stint box around Lap {opt} before tyre cliff"
            ),
            (Some(deg), Some(opt)) => format!(
                "Strong stint pace ({deg:+.3}s/lap trend); can extend cleanly to Lap {opt}"
            ),
            _ => "Complete 2+ clean laps to calculate stint degradation and optimal crossover".into(),
        };
        s.programme.stint.pace_deg_sec_per_lap = pace_deg;
        s.programme.stint.consistency_spread_ms = spread_ms;
        s.programme.stint.optimal_stint_laps = opt_laps;
        s.programme.stint.stint_advice = stint_advice;
    }
}

impl Default for TelemetryEngine {
    fn default() -> Self {
        Self::new()
    }
}
