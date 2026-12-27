//! Differential proofs for tuple-variant wildcard class-name matches.
//!
//! The private object and enum definitions plus their `LuaObject` impls are
//! extracted byte-for-byte from the pinned pz-rs checkout by
//! `pz_class_names.sh`; only the expected strings come from executing that
//! extracted Rust here.
use pz_characters::population::Population;
use pz_core::weather::PeriodId;
use pz_kahlua::value::LuaObject;
use std::any::Any;
use std::cell::RefCell;
use std::fmt::Write;
use std::rc::Rc;

use pz_lua_api::bind_appearance::{
    BEARD_STYLES_CLASS, BEARD_STYLE_CLASS, HAIR_STYLES_CLASS, HAIR_STYLE_CLASS, VOICE_STYLES_CLASS,
    VOICE_STYLE_CLASS,
};
use pz_lua_api::bind_climate::{
    AIR_FRONT_CLASS, CLIMATE_BOOL_CLASS, CLIMATE_COLOR_CLASS, CLIMATE_FLOAT_CLASS,
    CLIMATE_FORECASTER_CLASS, CLIMATE_HISTORY_CLASS, CLIMATE_MANAGER_CLASS, CLIMATE_MOON_CLASS,
    DAY_FORECAST_CLASS, DAY_INFO_CLASS, EROSION_SEASON_CLASS, FORECAST_VALUE_CLASS,
    GAME_TIME_CLASS, THUNDER_CLOUD_CLASS, THUNDER_STORM_CLASS, WEATHER_PERIOD_CLASS,
    WEATHER_STAGE_CLASS,
};

fn blood_text(text: &str) -> String {
    format!("{text:?}").replace('$', r"\u{24}")
}

mod appearance_extracted {
    use super::*;
    include!("appearance_key_extracted.rs");
    include!("appearance_object_extracted.rs");
    include!("appearance_impl_extracted.rs");

    pub fn object(key: Key) -> AppearanceObject {
        AppearanceObject {
            key,
            pop: Rc::new(RefCell::new(Population::default())),
        }
    }

    pub fn cases() -> Vec<(Key, &'static str)> {
        vec![
            (Key::HairStyles, ".HairStyles"),
            (Key::BeardStyles, ".BeardStyles"),
            (Key::VoiceStyles, ".VoiceStyles"),
            (Key::Hair(false, 0), ".Hair { field0: false, field1: 0u64 }"),
            (
                Key::Hair(true, usize::MAX),
                ".Hair { field0: true, field1: 18446744073709551615u64 }",
            ),
            (Key::Beard(0), ".Beard { field0: 0u64 }"),
            (
                Key::Beard(usize::MAX),
                ".Beard { field0: 18446744073709551615u64 }",
            ),
            (Key::Voice(0), ".Voice { field0: 0u64 }"),
            (
                Key::Voice(usize::MAX),
                ".Voice { field0: 18446744073709551615u64 }",
            ),
        ]
    }

    pub fn tests() -> String {
        let mut out = String::new();
        for (i, (key, blood_key)) in cases().into_iter().enumerate() {
            let object = object(key);
            writeln!(out, "test \"appearance class {i}\" {{").unwrap();
            writeln!(out, "    let key: Key = {blood_key}").unwrap();
            writeln!(out, "    let object = AppearanceObjectView {{ key: key }}").unwrap();
            writeln!(
                out,
                "    assert bind_appearance__AppearanceObject_class_name(object) == {}",
                super::blood_text(object.class_name())
            )
            .unwrap();
            writeln!(out, "}}").unwrap();
        }
        out
    }
}

mod climate_extracted {
    use super::*;
    include!("climate_front_extracted.rs");
    include!("climate_season_ref_extracted.rs");
    include!("climate_obj_extracted.rs");
    include!("climate_object_extracted.rs");
    include!("climate_impl_extracted.rs");

    pub fn object(obj: Obj) -> ClimateObject {
        ClimateObject(obj)
    }

    fn front_period() -> Front {
        Front::Period(PeriodId::Main)
    }

    pub fn cases() -> Vec<(Obj, &'static str)> {
        vec![
            (Obj::GameTime, ".GameTime"),
            (Obj::Climate, ".Climate"),
            (Obj::Float(0), ".Float { field0: 0u64 }"),
            (
                Obj::Float(usize::MAX),
                ".Float { field0: 18446744073709551615u64 }",
            ),
            (
                Obj::Color(usize::MAX),
                ".Color { field0: 18446744073709551615u64 }",
            ),
            (
                Obj::Bool(usize::MAX),
                ".Bool { field0: 18446744073709551615u64 }",
            ),
            (Obj::Front(front_period()), "front_period"),
            (Obj::Front(Front::Forecast(usize::MAX)), "front_forecast"),
            (Obj::DayInfo(SeasonRef::Erosion), "day_erosion"),
            (Obj::DayInfo(SeasonRef::Next), "day_next"),
            (Obj::Season(SeasonRef::Previous), "season_previous"),
            (Obj::Season(SeasonRef::Current), "season_current"),
            (Obj::Period(PeriodId::Main), "period_main"),
            (
                Obj::Period(PeriodId::Forecast(usize::MAX)),
                "period_forecast",
            ),
            (Obj::Stage(PeriodId::Main, 0), "stage_main"),
            (
                Obj::Stage(PeriodId::Forecast(usize::MAX), usize::MAX),
                "stage_forecast",
            ),
            (Obj::Thunder, ".Thunder"),
            (
                Obj::Cloud(usize::MAX),
                ".Cloud { field0: 18446744073709551615u64 }",
            ),
            (Obj::Forecaster, ".Forecaster"),
            (
                Obj::Forecast(usize::MAX),
                ".Forecast { field0: 18446744073709551615u64 }",
            ),
            (Obj::ForecastValue(usize::MAX, u8::MAX), "forecast_value"),
            (Obj::History, ".History"),
            (Obj::Moon, ".Moon"),
        ]
    }

    pub fn tests() -> String {
        let mut out = String::new();
        for (i, (obj, label)) in cases().into_iter().enumerate() {
            let object = object(obj);
            writeln!(out, "test \"climate class {i}\" {{").unwrap();
            out.push_str(super::climate_prelude());
            writeln!(
                out,
                "    let value: Obj = {}",
                super::climate_variant_expr(label)
            )
            .unwrap();
            writeln!(out, "    let object = ClimateObject {{ field0: value }}").unwrap();
            writeln!(
                out,
                "    assert bind_climate__ClimateObject_class_name(object) == {}",
                super::blood_text(object.class_name())
            )
            .unwrap();
            writeln!(out, "}}").unwrap();
        }
        out
    }
}

fn appearance_tests() -> String {
    appearance_extracted::tests()
}

fn climate_prelude() -> &'static str {
    r#"    let period_main: ba_pz_core.PeriodId = .Main
    let period_last: ba_pz_core.PeriodId = .Forecast { field0: 18446744073709551615u64 }
    let front_period_value: Front = .Period { field0: period_main }
    let front_forecast_value: Front = .Forecast { field0: 18446744073709551615u64 }
    let season_erosion: SeasonRef_2 = .Erosion
    let season_previous: SeasonRef_2 = .Previous
    let season_current: SeasonRef_2 = .Current
    let season_next: SeasonRef_2 = .Next
"#
}

fn climate_value_expr(label: &str) -> String {
    match label {
        "front_period" => "front_period_value".into(),
        "front_forecast" => "front_forecast_value".into(),
        "day_erosion" => "season_erosion".into(),
        "day_next" => "season_next".into(),
        "season_previous" => "season_previous".into(),
        "season_current" => "season_current".into(),
        "period_main" => "period_main".into(),
        "period_forecast" => "period_last".into(),
        "stage_main" => ".Stage { field0: period_main, field1: 0u64 }".into(),
        "stage_forecast" => {
            ".Stage { field0: period_last, field1: 18446744073709551615u64 }".into()
        }
        "forecast_value" => {
            ".ForecastValue { field0: 18446744073709551615u64, field1: 255u8 }".into()
        }
        other => other.into(),
    }
}

fn climate_variant_expr(label: &str) -> String {
    match label {
        "front_period" => ".Front { field0: front_period_value }".into(),
        "front_forecast" => ".Front { field0: front_forecast_value }".into(),
        "day_erosion" => ".DayInfo { field0: season_erosion }".into(),
        "day_next" => ".DayInfo { field0: season_next }".into(),
        "season_previous" => ".Season { field0: season_previous }".into(),
        "season_current" => ".Season { field0: season_current }".into(),
        "period_main" => ".Period { field0: period_main }".into(),
        "period_forecast" => ".Period { field0: period_last }".into(),
        other => climate_value_expr(other),
    }
}

fn climate_tests() -> String {
    climate_extracted::tests()
}

pub fn generate(output: &std::path::Path) -> std::io::Result<()> {
    std::fs::write(
        output.join("class_names_test.blood"),
        "namespace ba_pz_lua_api\n".to_string() + &appearance_tests() + &climate_tests(),
    )
}
