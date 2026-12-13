//! Zero-allocation bounds-checked little-endian binary reader for all 10 F1 2020 UDP packets.

use super::packets::*;

#[derive(Debug, Clone)]
pub enum Packet {
    Motion(PacketMotionData),
    Session(PacketSessionData),
    LapData(PacketLapData),
    Event(PacketEventData),
    Participants(PacketParticipantsData),
    CarSetup(PacketCarSetupData),
    CarTelemetry(PacketCarTelemetryData),
    CarStatus(PacketCarStatusData),
    FinalClassification(PacketFinalClassificationData),
    LobbyInfo(PacketLobbyInfoData),
}

struct Reader<'a> {
    buf: &'a [u8],
    pos: usize,
}

impl<'a> Reader<'a> {
    fn new(buf: &'a [u8]) -> Self {
        Self { buf, pos: 0 }
    }

    #[inline]
    fn take(&mut self, n: usize) -> Option<&'a [u8]> {
        let end = self.pos.checked_add(n)?;
        if end > self.buf.len() {
            return None;
        }
        let s = &self.buf[self.pos..end];
        self.pos = end;
        Some(s)
    }

    #[inline]
    fn u8(&mut self) -> Option<u8> {
        Some(self.take(1)?[0])
    }

    #[inline]
    fn i8(&mut self) -> Option<i8> {
        Some(self.u8()? as i8)
    }

    #[inline]
    fn u16(&mut self) -> Option<u16> {
        let s = self.take(2)?;
        Some(u16::from_le_bytes([s[0], s[1]]))
    }

    #[inline]
    fn i16(&mut self) -> Option<i16> {
        let s = self.take(2)?;
        Some(i16::from_le_bytes([s[0], s[1]]))
    }

    #[inline]
    fn u32(&mut self) -> Option<u32> {
        let s = self.take(4)?;
        Some(u32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    fn u64(&mut self) -> Option<u64> {
        let s = self.take(8)?;
        Some(u64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }

    #[inline]
    fn f32(&mut self) -> Option<f32> {
        let s = self.take(4)?;
        Some(f32::from_le_bytes([s[0], s[1], s[2], s[3]]))
    }

    #[inline]
    fn f64(&mut self) -> Option<f64> {
        let s = self.take(8)?;
        Some(f64::from_le_bytes([s[0], s[1], s[2], s[3], s[4], s[5], s[6], s[7]]))
    }

    #[inline]
    fn cstr48(&mut self) -> Option<String> {
        let raw = self.take(48)?;
        let nul = raw.iter().position(|&b| b == 0).unwrap_or(48);
        Some(String::from_utf8_lossy(&raw[..nul]).trim().to_string())
    }
}

fn read_header(r: &mut Reader<'_>) -> Option<PacketHeader> {
    let header = PacketHeader {
        packet_format: r.u16()?,
        game_major_version: r.u8()?,
        game_minor_version: r.u8()?,
        packet_version: r.u8()?,
        packet_id: r.u8()?,
        session_uid: r.u64()?,
        session_time: r.f32()?,
        frame_identifier: r.u32()?,
        player_car_index: r.u8()?,
        secondary_player_car_index: r.u8()?,
    };
    if header.packet_format != 2020 {
        return None;
    }
    Some(header)
}

pub fn decode_packet(bytes: &[u8]) -> Option<Packet> {
    if bytes.len() < 24 {
        return None;
    }
    let mut r = Reader::new(bytes);
    let header = read_header(&mut r)?;
    match header.packet_id {
        0 => decode_motion(header, &mut r).map(Packet::Motion),
        1 => decode_session(header, &mut r).map(Packet::Session),
        2 => decode_lap_data(header, &mut r).map(Packet::LapData),
        3 => decode_event(header, &mut r).map(Packet::Event),
        4 => decode_participants(header, &mut r).map(Packet::Participants),
        5 => decode_car_setup(header, &mut r).map(Packet::CarSetup),
        6 => decode_car_telemetry(header, &mut r).map(Packet::CarTelemetry),
        7 => decode_car_status(header, &mut r).map(Packet::CarStatus),
        8 => decode_final_classification(header, &mut r).map(Packet::FinalClassification),
        9 => decode_lobby_info(header, &mut r).map(Packet::LobbyInfo),
        _ => None,
    }
}

fn decode_motion(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketMotionData> {
    let mut car_motion_data = Vec::with_capacity(22);
    for _ in 0..22 {
        car_motion_data.push(CarMotionData {
            world_position_x: r.f32()?,
            world_position_y: r.f32()?,
            world_position_z: r.f32()?,
            world_velocity_x: r.f32()?,
            world_velocity_y: r.f32()?,
            world_velocity_z: r.f32()?,
            world_forward_dir_x: r.i16()?,
            world_forward_dir_y: r.i16()?,
            world_forward_dir_z: r.i16()?,
            world_right_dir_x: r.i16()?,
            world_right_dir_y: r.i16()?,
            world_right_dir_z: r.i16()?,
            g_force_lateral: r.f32()?,
            g_force_longitudinal: r.f32()?,
            g_force_vertical: r.f32()?,
            yaw: r.f32()?,
            pitch: r.f32()?,
            roll: r.f32()?,
        });
    }
    Some(PacketMotionData {
        header,
        car_motion_data,
        suspension_position: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
        suspension_velocity: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
        suspension_acceleration: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
        wheel_speed: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
        wheel_slip: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
        local_velocity: [r.f32()?, r.f32()?, r.f32()?],
        angular_velocity: [r.f32()?, r.f32()?, r.f32()?],
        angular_acceleration: [r.f32()?, r.f32()?, r.f32()?],
        front_wheels_angle: r.f32()?,
    })
}

fn decode_session(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketSessionData> {
    let weather = r.u8()?;
    let track_temperature = r.i8()?;
    let air_temperature = r.i8()?;
    let total_laps = r.u8()?;
    let track_length = r.u16()?;
    let session_type = r.u8()?;
    let track_id = r.i8()?;
    let formula = r.u8()?;
    let session_time_left = r.u16()?;
    let session_duration = r.u16()?;
    let pit_speed_limit = r.u8()?;
    let game_paused = r.u8()?;
    let is_spectating = r.u8()?;
    let spectator_car_index = r.u8()?;
    let sli_pro_native_support = r.u8()?;
    let num_marshal_zones = r.u8()?;
    let mut marshal_zones = Vec::with_capacity(21);
    for _ in 0..21 {
        marshal_zones.push(MarshalZone {
            zone_start: r.f32()?,
            zone_flag: r.i8()?,
        });
    }
    let safety_car_status = r.u8()?;
    let network_game = r.u8()?;
    let num_weather_forecast_samples = r.u8()?;
    let mut weather_forecast_samples = Vec::with_capacity(20);
    for _ in 0..20 {
        weather_forecast_samples.push(WeatherForecastSample {
            session_type: r.u8()?,
            time_offset: r.u8()?,
            weather: r.u8()?,
            track_temperature: r.i8()?,
            air_temperature: r.i8()?,
        });
    }
    Some(PacketSessionData {
        header,
        weather,
        track_temperature,
        air_temperature,
        total_laps,
        track_length,
        session_type,
        track_id,
        formula,
        session_time_left,
        session_duration,
        pit_speed_limit,
        game_paused,
        is_spectating,
        spectator_car_index,
        sli_pro_native_support,
        num_marshal_zones,
        marshal_zones,
        safety_car_status,
        network_game,
        num_weather_forecast_samples,
        weather_forecast_samples,
    })
}

fn decode_lap_data(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketLapData> {
    let mut lap_data = Vec::with_capacity(22);
    for _ in 0..22 {
        lap_data.push(LapData {
            last_lap_time: r.f32()?,
            current_lap_time: r.f32()?,
            sector1_ms: r.u16()?,
            sector2_ms: r.u16()?,
            best_lap_time: r.f32()?,
            best_lap_num: r.u8()?,
            best_lap_s1_ms: r.u16()?,
            best_lap_s2_ms: r.u16()?,
            best_lap_s3_ms: r.u16()?,
            best_overall_s1_ms: r.u16()?,
            best_overall_s1_lap_num: r.u8()?,
            best_overall_s2_ms: r.u16()?,
            best_overall_s2_lap_num: r.u8()?,
            best_overall_s3_ms: r.u16()?,
            best_overall_s3_lap_num: r.u8()?,
            lap_distance: r.f32()?,
            total_distance: r.f32()?,
            safety_car_delta: r.f32()?,
            car_position: r.u8()?,
            current_lap_num: r.u8()?,
            pit_status: r.u8()?,
            sector: r.u8()?,
            current_lap_invalid: r.u8()?,
            penalties: r.u8()?,
            grid_position: r.u8()?,
            driver_status: r.u8()?,
            result_status: r.u8()?,
        });
    }
    Some(PacketLapData { header, lap_data })
}

fn decode_event(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketEventData> {
    let code_bytes = r.take(4)?;
    let event_code = String::from_utf8_lossy(code_bytes).trim_end_matches('\0').to_string();
    let payload = r.take(7)?;
    let details = match event_code.as_str() {
        "FTLP" => EventDetails::FastestLap {
            vehicle_idx: payload[0],
            lap_time: f32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]),
        },
        "RTMT" => EventDetails::Retirement { vehicle_idx: payload[0] },
        "TMPT" => EventDetails::TeamMateInPits { vehicle_idx: payload[0] },
        "RCWN" => EventDetails::RaceWinner { vehicle_idx: payload[0] },
        "PENA" => EventDetails::Penalty {
            penalty_type: payload[0],
            infringement_type: payload[1],
            vehicle_idx: payload[2],
            other_vehicle_idx: payload[3],
            time: payload[4],
            lap_num: payload[5],
            places_gained: payload[6],
        },
        "SPTP" => EventDetails::SpeedTrap {
            vehicle_idx: payload[0],
            speed: f32::from_le_bytes([payload[1], payload[2], payload[3], payload[4]]),
        },
        _ => EventDetails::None,
    };
    Some(PacketEventData {
        header,
        event_code,
        details,
    })
}

fn decode_participants(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketParticipantsData> {
    let num_active_cars = r.u8()?;
    let mut participants = Vec::with_capacity(22);
    for _ in 0..22 {
        participants.push(ParticipantData {
            ai_controlled: r.u8()?,
            driver_id: r.u8()?,
            team_id: r.u8()?,
            race_number: r.u8()?,
            nationality: r.u8()?,
            name: r.cstr48()?,
            your_telemetry: r.u8()?,
        });
    }
    Some(PacketParticipantsData {
        header,
        num_active_cars,
        participants,
    })
}

fn decode_car_setup(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketCarSetupData> {
    let mut car_setups = Vec::with_capacity(22);
    for _ in 0..22 {
        car_setups.push(CarSetupData {
            front_wing: r.u8()?,
            rear_wing: r.u8()?,
            on_throttle: r.u8()?,
            off_throttle: r.u8()?,
            front_camber: r.f32()?,
            rear_camber: r.f32()?,
            front_toe: r.f32()?,
            rear_toe: r.f32()?,
            front_suspension: r.u8()?,
            rear_suspension: r.u8()?,
            front_anti_roll_bar: r.u8()?,
            rear_anti_roll_bar: r.u8()?,
            front_suspension_height: r.u8()?,
            rear_suspension_height: r.u8()?,
            brake_pressure: r.u8()?,
            brake_bias: r.u8()?,
            rear_left_tyre_pressure: r.f32()?,
            rear_right_tyre_pressure: r.f32()?,
            front_left_tyre_pressure: r.f32()?,
            front_right_tyre_pressure: r.f32()?,
            ballast: r.u8()?,
            fuel_load: r.f32()?,
        });
    }
    Some(PacketCarSetupData { header, car_setups })
}

fn decode_car_telemetry(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketCarTelemetryData> {
    let mut car_telemetry_data = Vec::with_capacity(22);
    for _ in 0..22 {
        car_telemetry_data.push(CarTelemetryData {
            speed: r.u16()?,
            throttle: r.f32()?,
            steer: r.f32()?,
            brake: r.f32()?,
            clutch: r.u8()?,
            gear: r.i8()?,
            engine_rpm: r.u16()?,
            drs: r.u8()?,
            rev_lights_percent: r.u8()?,
            brakes_temperature: [r.u16()?, r.u16()?, r.u16()?, r.u16()?],
            tyres_surface_temperature: [r.u8()?, r.u8()?, r.u8()?, r.u8()?],
            tyres_inner_temperature: [r.u8()?, r.u8()?, r.u8()?, r.u8()?],
            engine_temperature: r.u16()?,
            tyres_pressure: [r.f32()?, r.f32()?, r.f32()?, r.f32()?],
            surface_type: [r.u8()?, r.u8()?, r.u8()?, r.u8()?],
        });
    }
    Some(PacketCarTelemetryData {
        header,
        car_telemetry_data,
        button_status: r.u32()?,
        mfd_panel_index: r.u8()?,
        mfd_panel_index_secondary: r.u8()?,
        suggested_gear: r.i8()?,
    })
}

fn decode_car_status(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketCarStatusData> {
    let mut car_status_data = Vec::with_capacity(22);
    for _ in 0..22 {
        car_status_data.push(CarStatusData {
            traction_control: r.u8()?,
            anti_lock_brakes: r.u8()?,
            fuel_mix: r.u8()?,
            front_brake_bias: r.u8()?,
            pit_limiter_status: r.u8()?,
            fuel_in_tank: r.f32()?,
            fuel_capacity: r.f32()?,
            fuel_remaining_laps: r.f32()?,
            max_rpm: r.u16()?,
            idle_rpm: r.u16()?,
            max_gears: r.u8()?,
            drs_allowed: r.u8()?,
            drs_activation_distance: r.u16()?,
            tyres_wear: [r.u8()?, r.u8()?, r.u8()?, r.u8()?],
            actual_tyre_compound: r.u8()?,
            visual_tyre_compound: r.u8()?,
            tyres_age_laps: r.u8()?,
            tyres_damage: [r.u8()?, r.u8()?, r.u8()?, r.u8()?],
            front_left_wing_damage: r.u8()?,
            front_right_wing_damage: r.u8()?,
            rear_wing_damage: r.u8()?,
            drs_fault: r.u8()?,
            engine_damage: r.u8()?,
            gear_box_damage: r.u8()?,
            vehicle_fia_flags: r.i8()?,
            ers_store_energy: r.f32()?,
            ers_deploy_mode: r.u8()?,
            ers_harvested_mguk: r.f32()?,
            ers_harvested_mguh: r.f32()?,
            ers_deployed_this_lap: r.f32()?,
        });
    }
    Some(PacketCarStatusData { header, car_status_data })
}

fn decode_final_classification(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketFinalClassificationData> {
    let num_cars = r.u8()?;
    let mut classification_data = Vec::with_capacity(22);
    for _ in 0..22 {
        classification_data.push(FinalClassificationData {
            position: r.u8()?,
            num_laps: r.u8()?,
            grid_position: r.u8()?,
            points: r.u8()?,
            num_pit_stops: r.u8()?,
            result_status: r.u8()?,
            best_lap_time: r.f32()?,
            total_race_time: r.f64()?,
            penalties_time: r.u8()?,
            num_penalties: r.u8()?,
            num_tyre_stints: r.u8()?,
            tyre_stints_actual: [r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?],
            tyre_stints_visual: [r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?, r.u8()?],
        });
    }
    Some(PacketFinalClassificationData {
        header,
        num_cars,
        classification_data,
    })
}

fn decode_lobby_info(header: PacketHeader, r: &mut Reader<'_>) -> Option<PacketLobbyInfoData> {
    let num_players = r.u8()?;
    let mut lobby_players = Vec::with_capacity(22);
    for _ in 0..22 {
        lobby_players.push(LobbyInfoData {
            ai_controlled: r.u8()?,
            team_id: r.u8()?,
            nationality: r.u8()?,
            name: r.cstr48()?,
            ready_status: r.u8()?,
        });
    }
    Some(PacketLobbyInfoData {
        header,
        num_players,
        lobby_players,
    })
}
