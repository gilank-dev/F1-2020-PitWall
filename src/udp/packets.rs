//! Data structures matching the Codemasters F1 2020 UDP Telemetry specification (Packets 0..9).

#[derive(Debug, Clone, Copy, Default)]
pub struct PacketHeader {
    pub packet_format: u16,
    pub game_major_version: u8,
    pub game_minor_version: u8,
    pub packet_version: u8,
    pub packet_id: u8,
    pub session_uid: u64,
    pub session_time: f32,
    pub frame_identifier: u32,
    pub player_car_index: u8,
    pub secondary_player_car_index: u8,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CarMotionData {
    pub world_position_x: f32,
    pub world_position_y: f32,
    pub world_position_z: f32,
    pub world_velocity_x: f32,
    pub world_velocity_y: f32,
    pub world_velocity_z: f32,
    pub world_forward_dir_x: i16,
    pub world_forward_dir_y: i16,
    pub world_forward_dir_z: i16,
    pub world_right_dir_x: i16,
    pub world_right_dir_y: i16,
    pub world_right_dir_z: i16,
    pub g_force_lateral: f32,
    pub g_force_longitudinal: f32,
    pub g_force_vertical: f32,
    pub yaw: f32,
    pub pitch: f32,
    pub roll: f32,
}

#[derive(Debug, Clone)]
pub struct PacketMotionData {
    pub header: PacketHeader,
    pub car_motion_data: Vec<CarMotionData>, // 22 cars
    pub suspension_position: [f32; 4],     // RL, RR, FL, FR
    pub suspension_velocity: [f32; 4],
    pub suspension_acceleration: [f32; 4],
    pub wheel_speed: [f32; 4],
    pub wheel_slip: [f32; 4],
    pub local_velocity: [f32; 3],
    pub angular_velocity: [f32; 3],
    pub angular_acceleration: [f32; 3],
    pub front_wheels_angle: f32,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct MarshalZone {
    pub zone_start: f32,
    pub zone_flag: i8,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct WeatherForecastSample {
    pub session_type: u8,
    pub time_offset: u8,
    pub weather: u8,
    pub track_temperature: i8,
    pub air_temperature: i8,
}

#[derive(Debug, Clone)]
pub struct PacketSessionData {
    pub header: PacketHeader,
    pub weather: u8,
    pub track_temperature: i8,
    pub air_temperature: i8,
    pub total_laps: u8,
    pub track_length: u16,
    pub session_type: u8,
    pub track_id: i8,
    pub formula: u8,
    pub session_time_left: u16,
    pub session_duration: u16,
    pub pit_speed_limit: u8,
    pub game_paused: u8,
    pub is_spectating: u8,
    pub spectator_car_index: u8,
    pub sli_pro_native_support: u8,
    pub num_marshal_zones: u8,
    pub marshal_zones: Vec<MarshalZone>,
    pub safety_car_status: u8,
    pub network_game: u8,
    pub num_weather_forecast_samples: u8,
    pub weather_forecast_samples: Vec<WeatherForecastSample>,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct LapData {
    pub last_lap_time: f32,
    pub current_lap_time: f32,
    pub sector1_ms: u16,
    pub sector2_ms: u16,
    pub best_lap_time: f32,
    pub best_lap_num: u8,
    pub best_lap_s1_ms: u16,
    pub best_lap_s2_ms: u16,
    pub best_lap_s3_ms: u16,
    pub best_overall_s1_ms: u16,
    pub best_overall_s1_lap_num: u8,
    pub best_overall_s2_ms: u16,
    pub best_overall_s2_lap_num: u8,
    pub best_overall_s3_ms: u16,
    pub best_overall_s3_lap_num: u8,
    pub lap_distance: f32,
    pub total_distance: f32,
    pub safety_car_delta: f32,
    pub car_position: u8,
    pub current_lap_num: u8,
    pub pit_status: u8,
    pub sector: u8,
    pub current_lap_invalid: u8,
    pub penalties: u8,
    pub grid_position: u8,
    pub driver_status: u8,
    pub result_status: u8,
}

#[derive(Debug, Clone)]
pub struct PacketLapData {
    pub header: PacketHeader,
    pub lap_data: Vec<LapData>, // 22 cars
}

#[derive(Debug, Clone)]
pub enum EventDetails {
    FastestLap { vehicle_idx: u8, lap_time: f32 },
    Retirement { vehicle_idx: u8 },
    TeamMateInPits { vehicle_idx: u8 },
    RaceWinner { vehicle_idx: u8 },
    Penalty {
        penalty_type: u8,
        infringement_type: u8,
        vehicle_idx: u8,
        other_vehicle_idx: u8,
        time: u8,
        lap_num: u8,
        places_gained: u8,
    },
    SpeedTrap { vehicle_idx: u8, speed: f32 },
    None,
}

#[derive(Debug, Clone)]
pub struct PacketEventData {
    pub header: PacketHeader,
    pub event_code: String,
    pub details: EventDetails,
}

#[derive(Debug, Clone)]
pub struct ParticipantData {
    pub ai_controlled: u8,
    pub driver_id: u8,
    pub team_id: u8,
    pub race_number: u8,
    pub nationality: u8,
    pub name: String,
    pub your_telemetry: u8,
}

#[derive(Debug, Clone)]
pub struct PacketParticipantsData {
    pub header: PacketHeader,
    pub num_active_cars: u8,
    pub participants: Vec<ParticipantData>, // 22 cars
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CarSetupData {
    pub front_wing: u8,
    pub rear_wing: u8,
    pub on_throttle: u8,
    pub off_throttle: u8,
    pub front_camber: f32,
    pub rear_camber: f32,
    pub front_toe: f32,
    pub rear_toe: f32,
    pub front_suspension: u8,
    pub rear_suspension: u8,
    pub front_anti_roll_bar: u8,
    pub rear_anti_roll_bar: u8,
    pub front_suspension_height: u8,
    pub rear_suspension_height: u8,
    pub brake_pressure: u8,
    pub brake_bias: u8,
    pub rear_left_tyre_pressure: f32,
    pub rear_right_tyre_pressure: f32,
    pub front_left_tyre_pressure: f32,
    pub front_right_tyre_pressure: f32,
    pub ballast: u8,
    pub fuel_load: f32,
}

#[derive(Debug, Clone)]
pub struct PacketCarSetupData {
    pub header: PacketHeader,
    pub car_setups: Vec<CarSetupData>, // 22 cars
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CarTelemetryData {
    pub speed: u16,
    pub throttle: f32,
    pub steer: f32,
    pub brake: f32,
    pub clutch: u8,
    pub gear: i8,
    pub engine_rpm: u16,
    pub drs: u8,
    pub rev_lights_percent: u8,
    pub brakes_temperature: [u16; 4],        // RL, RR, FL, FR
    pub tyres_surface_temperature: [u8; 4],  // RL, RR, FL, FR
    pub tyres_inner_temperature: [u8; 4],    // RL, RR, FL, FR
    pub engine_temperature: u16,
    pub tyres_pressure: [f32; 4],            // RL, RR, FL, FR
    pub surface_type: [u8; 4],               // RL, RR, FL, FR
}

#[derive(Debug, Clone)]
pub struct PacketCarTelemetryData {
    pub header: PacketHeader,
    pub car_telemetry_data: Vec<CarTelemetryData>, // 22 cars
    pub button_status: u32,
    pub mfd_panel_index: u8,
    pub mfd_panel_index_secondary: u8,
    pub suggested_gear: i8,
}

#[derive(Debug, Clone, Copy, Default)]
pub struct CarStatusData {
    pub traction_control: u8,
    pub anti_lock_brakes: u8,
    pub fuel_mix: u8,
    pub front_brake_bias: u8,
    pub pit_limiter_status: u8,
    pub fuel_in_tank: f32,
    pub fuel_capacity: f32,
    pub fuel_remaining_laps: f32,
    pub max_rpm: u16,
    pub idle_rpm: u16,
    pub max_gears: u8,
    pub drs_allowed: u8,
    pub drs_activation_distance: u16,
    pub tyres_wear: [u8; 4],       // RL, RR, FL, FR
    pub actual_tyre_compound: u8,
    pub visual_tyre_compound: u8,
    pub tyres_age_laps: u8,
    pub tyres_damage: [u8; 4],     // RL, RR, FL, FR
    pub front_left_wing_damage: u8,
    pub front_right_wing_damage: u8,
    pub rear_wing_damage: u8,
    pub drs_fault: u8,
    pub engine_damage: u8,
    pub gear_box_damage: u8,
    pub vehicle_fia_flags: i8,
    pub ers_store_energy: f32,
    pub ers_deploy_mode: u8,
    pub ers_harvested_mguk: f32,
    pub ers_harvested_mguh: f32,
    pub ers_deployed_this_lap: f32,
}

#[derive(Debug, Clone)]
pub struct PacketCarStatusData {
    pub header: PacketHeader,
    pub car_status_data: Vec<CarStatusData>, // 22 cars
}

#[derive(Debug, Clone, Copy, Default)]
pub struct FinalClassificationData {
    pub position: u8,
    pub num_laps: u8,
    pub grid_position: u8,
    pub points: u8,
    pub num_pit_stops: u8,
    pub result_status: u8,
    pub best_lap_time: f32,
    pub total_race_time: f64,
    pub penalties_time: u8,
    pub num_penalties: u8,
    pub num_tyre_stints: u8,
    pub tyre_stints_actual: [u8; 8],
    pub tyre_stints_visual: [u8; 8],
}

#[derive(Debug, Clone)]
pub struct PacketFinalClassificationData {
    pub header: PacketHeader,
    pub num_cars: u8,
    pub classification_data: Vec<FinalClassificationData>, // 22 cars
}

#[derive(Debug, Clone)]
pub struct LobbyInfoData {
    pub ai_controlled: u8,
    pub team_id: u8,
    pub nationality: u8,
    pub name: String,
    pub ready_status: u8,
}

#[derive(Debug, Clone)]
pub struct PacketLobbyInfoData {
    pub header: PacketHeader,
    pub num_players: u8,
    pub lobby_players: Vec<LobbyInfoData>, // 22 entries
}
