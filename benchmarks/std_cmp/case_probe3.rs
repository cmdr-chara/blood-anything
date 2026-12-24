
use std::fmt;
use std::str::FromStr;

pub trait IntoPressureUnit {
    fn into_pressure_unit(self) -> Result<PressureUnit, String>;
}

impl IntoPressureUnit for PressureUnit {
    fn into_pressure_unit(self) -> Result<PressureUnit, String> {
        Ok(self)
    }
}

impl IntoPressureUnit for &str {
    fn into_pressure_unit(self) -> Result<PressureUnit, String> {
        PressureUnit::from_str(self)
    }
}

impl IntoPressureUnit for String {
    fn into_pressure_unit(self) -> Result<PressureUnit, String> {
        PressureUnit::from_str(&self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum PressureUnit {
    Pascal,
    Kilopascal,
    Megapascal,
    Gigapascal,
    Hectopascal,

    Atmosphere,
    TechnicalAtmosphere,
    TotalAtmosphere,

    Torr,
    Millitorr,

    Bar,
    Millibar,

    Psi,
    Ksi,
    OunceForcePerSquareInch,

    Barad,
    Pieze,

    MillimeterMercury,
    CentimeterMercury,
    InchMercury,
    MillimeterWater,
    CentimeterWater,
    InchWater,
    MeterSeawater,
    FootSeawater,
}

impl fmt::Display for PressureUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Pascal => "Pa",
            Self::Kilopascal => "kPa",
            Self::Megapascal => "MPa",
            Self::Gigapascal => "GPa",
            Self::Hectopascal => "hPa",
            Self::Atmosphere => "atm",
            Self::TechnicalAtmosphere => "at",
            Self::TotalAtmosphere => "ata",
            Self::Torr => "Torr",
            Self::Millitorr => "mTorr",
            Self::Bar => "bar",
            Self::Millibar => "mbar",
            Self::Psi => "psi",
            Self::Ksi => "ksi",
            Self::OunceForcePerSquareInch => "ozf/in²",
            Self::Barad => "Ba",
            Self::Pieze => "pz",
            Self::MillimeterMercury => "mmHg",
            Self::CentimeterMercury => "cmHg",
            Self::InchMercury => "inHg",
            Self::MillimeterWater => "mmH₂O",
            Self::CentimeterWater => "cmH₂O",
            Self::InchWater => "inH₂O",
            Self::MeterSeawater => "msw",
            Self::FootSeawater => "fsw",
        };
        write!(f, "{s}")
    }
}

impl PressureUnit {
    fn to_pascal_factor(self) -> f64 {
        match self {
            Self::Pascal => 1.0,
            Self::Kilopascal | Self::Pieze => 1_000.0,
            Self::Megapascal => 1_000_000.0,
            Self::Gigapascal => 1_000_000_000.0,
            Self::Hectopascal | Self::Millibar => 100.0,

            Self::Atmosphere | Self::TotalAtmosphere => 101_325.0,
            Self::TechnicalAtmosphere => 98_070.0,

            Self::Torr | Self::MillimeterMercury => 101_325.0 / 760.0,
            Self::Millitorr => 101_325.0 / 760_000.0,

            Self::Bar => 100_000.0,

            Self::Psi => 6_894.757_293_168,
            Self::Ksi => 6_894_757.293_168,
            Self::OunceForcePerSquareInch => 430.922_330_823,

            Self::Barad => 0.1,

            Self::CentimeterMercury => 101_325.0 / 76.0,
            Self::InchMercury => 3_386.389,
            Self::MillimeterWater => 9.806_65,
            Self::CentimeterWater => 98.0665,
            Self::InchWater => 249.088_908_333,
            Self::MeterSeawater => 10_000.0,
            Self::FootSeawater => 3_048.0,
        }
    }

    pub fn supported_units() -> Vec<&'static str> {
        vec![
            "Pa", "kPa", "MPa", "GPa", "hPa", "atm", "at", "ata", "Torr", "mTorr", "bar", "mbar",
            "psi", "ksi", "ozf/in²", "Ba", "pz", "mmHg", "cmHg", "inHg", "mmH₂O", "cmH₂O", "inH₂O",
            "msw", "fsw",
        ]
    }
}

impl FromStr for PressureUnit {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let unit = match s.to_lowercase().as_str() {
            "pa" | "pascal" => Self::Pascal,
            "kpa" | "kilopascal" => Self::Kilopascal,
            "mpa" | "megapascal" => Self::Megapascal,
            "gpa" | "gigapascal" => Self::Gigapascal,
            "hpa" | "hectopascal" => Self::Hectopascal,
            "atm" | "atmosphere" => Self::Atmosphere,
            "at" | "technical_atmosphere" | "kgf/cm2" => Self::TechnicalAtmosphere,
            "ata" | "total_atmosphere" => Self::TotalAtmosphere,
            "torr" => Self::Torr,
            "mtorr" | "millitorr" => Self::Millitorr,
            "bar" => Self::Bar,
            "mbar" | "millibar" => Self::Millibar,
            "psi" | "lb/in2" => Self::Psi,
            "ksi" => Self::Ksi,
            "ozf/in2" | "ounce_force_per_square_inch" => Self::OunceForcePerSquareInch,
            "ba" | "barad" => Self::Barad,
            "pz" | "pieze" => Self::Pieze,
            "mmhg" | "millimeter_mercury" => Self::MillimeterMercury,
            "cmhg" | "centimeter_mercury" => Self::CentimeterMercury,
            "inhg" | "inch_mercury" => Self::InchMercury,
            "mmh2o" | "millimeter_water" => Self::MillimeterWater,
            "cmh2o" | "centimeter_water" => Self::CentimeterWater,
            "inh2o" | "inch_water" => Self::InchWater,
            "msw" | "meter_seawater" => Self::MeterSeawater,
            "fsw" | "foot_seawater" => Self::FootSeawater,
            _ => return Err(format!("Unknown pressure unit: {s}")),
        };
        Ok(unit)
    }
}

pub fn convert_pressure<F, T>(value: f64, from_unit: F, to_unit: T) -> Result<f64, String>
where
    F: IntoPressureUnit,
    T: IntoPressureUnit,
{
    let from = from_unit.into_pressure_unit().map_err(|_| {
        format!(
            "Invalid 'from_unit' value. Supported values are:\n{}",
            PressureUnit::supported_units().join(", ")
        )
    })?;

    let to = to_unit.into_pressure_unit().map_err(|_| {
        format!(
            "Invalid 'to_unit' value. Supported values are:\n{}",
            PressureUnit::supported_units().join(", ")
        )
    })?;

    let pascals = value * from.to_pascal_factor();
    Ok(pascals / to.to_pascal_factor())
}



pub trait IntoWeightUnit {
    fn into_weight_unit(self) -> Result<WeightUnit, String>;
}

impl IntoWeightUnit for WeightUnit {
    fn into_weight_unit(self) -> Result<WeightUnit, String> {
        Ok(self)
    }
}

impl IntoWeightUnit for &str {
    fn into_weight_unit(self) -> Result<WeightUnit, String> {
        WeightUnit::from_str(self)
    }
}

impl IntoWeightUnit for String {
    fn into_weight_unit(self) -> Result<WeightUnit, String> {
        WeightUnit::from_str(&self)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum WeightUnit {
    Gigatonne,
    Megatonne,
    MetricTon,

    Kilogram,
    Gram,
    Milligram,
    Microgram,
    Nanogram,
    Picogram,

    LongTon,
    ShortTon,
    Hundredweight,
    Quarter,

    Stone,
    Pound,
    Ounce,
    Dram,
    Grain,

    TroyPound,
    TroyOunce,
    Pennyweight,

    Carat,
    AtomicMassUnit,
}

impl fmt::Display for WeightUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        let s = match self {
            Self::Gigatonne => "Gt",
            Self::Megatonne => "Mt",
            Self::MetricTon => "t",

            Self::Kilogram => "kg",
            Self::Gram => "g",
            Self::Milligram => "mg",
            Self::Microgram => "μg",
            Self::Nanogram => "ng",
            Self::Picogram => "pg",

            Self::LongTon => "long ton",
            Self::ShortTon => "short ton",
            Self::Hundredweight => "cwt",
            Self::Quarter => "qtr",

            Self::Stone => "st",
            Self::Pound => "lb",
            Self::Ounce => "oz",
            Self::Dram => "dr",
            Self::Grain => "gr",

            Self::TroyPound => "lb t",
            Self::TroyOunce => "oz t",
            Self::Pennyweight => "dwt",

            Self::Carat => "ct",
            Self::AtomicMassUnit => "amu",
        };
        write!(f, "{s}")
    }
}

impl WeightUnit {
    fn to_kilogram_factor(self) -> f64 {
        match self {
            Self::Gigatonne => 1e12,
            Self::Megatonne => 1e9,
            Self::MetricTon => 1_000.0,

            Self::Kilogram => 1.0,
            Self::Gram => 1e-3,
            Self::Milligram => 1e-6,
            Self::Microgram => 1e-9,
            Self::Nanogram => 1e-12,
            Self::Picogram => 1e-15,

            Self::LongTon => 1_016.046_908_8, // 2240 lb × 0.45359237 kg/lb
            Self::ShortTon => 907.184_74,     // 2000 lb × 0.45359237 kg/lb
            Self::Hundredweight => 50.802_345_44, // 112 lb × 0.45359237 kg/lb
            Self::Quarter => 12.700_586_36,   // 28 lb × 0.45359237 kg/lb

            Self::Stone => 6.350_293_18,      // 14 lb × 0.45359237 kg/lb
            Self::Pound => 0.453_592_37,      // Exactly defined
            Self::Ounce => 0.028_349_523_125, // 1/16 lb
            Self::Dram => 0.001_771_845_195_312_5, // 1/256 lb
            Self::Grain => 0.000_064_798_91,  // 1/7000 lb

            Self::TroyPound => 0.373_241_721_6, // Exactly defined
            Self::TroyOunce => 0.031_103_476_8, // 1/12 troy lb
            Self::Pennyweight => 0.001_555_173_84, // 1/240 troy lb

            Self::Carat => 0.000_2,                       // Exactly 200 mg
            Self::AtomicMassUnit => 1.660_539_066_60e-27, // 2019 CODATA value
        }
    }

    pub fn supported_units() -> Vec<&'static str> {
        vec![
            "gigatonne",
            "megatonne",
            "metric-ton",
            "kilogram",
            "gram",
            "milligram",
            "microgram",
            "nanogram",
            "picogram",
            "long-ton",
            "short-ton",
            "hundredweight",
            "quarter",
            "stone",
            "pound",
            "ounce",
            "dram",
            "grain",
            "troy-pound",
            "troy-ounce",
            "pennyweight",
            "carat",
            "atomic-mass-unit",
        ]
    }
}

impl FromStr for WeightUnit {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let unit = match s.to_lowercase().as_str() {
            "gigatonne" | "gt" | "gigaton" => Self::Gigatonne,
            "megatonne" | "mt" | "megaton" => Self::Megatonne,
            "metric-ton" | "metric_ton" | "tonne" | "t" | "ton" => Self::MetricTon,

            "kilogram" | "kg" | "kilo" => Self::Kilogram,
            "gram" | "g" | "gm" => Self::Gram,
            "milligram" | "mg" => Self::Milligram,
            "microgram" | "μg" | "ug" | "mcg" => Self::Microgram,
            "nanogram" | "ng" => Self::Nanogram,
            "picogram" | "pg" => Self::Picogram,

            "long-ton" | "long_ton" | "imperial_ton" | "uk_ton" => Self::LongTon,
            "short-ton" | "short_ton" | "us_ton" => Self::ShortTon,
            "hundredweight" | "cwt" => Self::Hundredweight,
            "quarter" | "qtr" => Self::Quarter,

            "stone" | "st" => Self::Stone,
            "pound" | "lb" | "lbs" => Self::Pound,
            "ounce" | "oz" => Self::Ounce,
            "dram" | "drachm" | "dr" => Self::Dram,
            "grain" | "gr" => Self::Grain,

            "troy-pound" | "troy_pound" | "lb_t" | "lbt" => Self::TroyPound,
            "troy-ounce" | "troy_ounce" | "oz_t" | "ozt" => Self::TroyOunce,
            "pennyweight" | "dwt" | "pwt" => Self::Pennyweight,

            "carat" | "carrat" | "ct" => Self::Carat,
            "atomic-mass-unit" | "atomic_mass_unit" | "amu" | "dalton" | "da" => {
                Self::AtomicMassUnit
            }
            _ => return Err(format!("Unknown weight unit: {s}")),
        };
        Ok(unit)
    }
}

pub fn convert_weight<F, T>(value: f64, from_unit: F, to_unit: T) -> Result<f64, String>
where
    F: IntoWeightUnit,
    T: IntoWeightUnit,
{
    let from = from_unit.into_weight_unit().map_err(|_| {
        format!(
            "Invalid 'from_unit' value. Supported values are:\n{}",
            WeightUnit::supported_units().join(", ")
        )
    })?;

    let to = to_unit.into_weight_unit().map_err(|_| {
        format!(
            "Invalid 'to_unit' value. Supported values are:\n{}",
            WeightUnit::supported_units().join(", ")
        )
    })?;

    let kilograms = value * from.to_kilogram_factor();
    Ok(kilograms / to.to_kilogram_factor())
}



#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum MetricLengthUnit {
    Meter,
    Kilometer,
    Megameter,
    Gigameter,
    Terameter,
    Petameter,
    Exameter,
    Zettameter,
    Yottameter,
}

impl MetricLengthUnit {
    pub fn exponent(&self) -> i32 {
        match self {
            MetricLengthUnit::Meter => 0,
            MetricLengthUnit::Kilometer => 3,
            MetricLengthUnit::Megameter => 6,
            MetricLengthUnit::Gigameter => 9,
            MetricLengthUnit::Terameter => 12,
            MetricLengthUnit::Petameter => 15,
            MetricLengthUnit::Exameter => 18,
            MetricLengthUnit::Zettameter => 21,
            MetricLengthUnit::Yottameter => 24,
        }
    }

    pub fn symbol(&self) -> &'static str {
        match self {
            MetricLengthUnit::Meter => "m",
            MetricLengthUnit::Kilometer => "km",
            MetricLengthUnit::Megameter => "Mm",
            MetricLengthUnit::Gigameter => "Gm",
            MetricLengthUnit::Terameter => "Tm",
            MetricLengthUnit::Petameter => "Pm",
            MetricLengthUnit::Exameter => "Em",
            MetricLengthUnit::Zettameter => "Zm",
            MetricLengthUnit::Yottameter => "Ym",
        }
    }
}

impl FromStr for MetricLengthUnit {
    type Err = String;

    fn from_str(s: &str) -> Result<Self, Self::Err> {
        let sanitized = s.to_lowercase().trim_end_matches('s').to_string();

        match sanitized.as_str() {
            "meter" | "metre" | "m" => Ok(MetricLengthUnit::Meter),
            "kilometer" | "kilometre" | "km" => Ok(MetricLengthUnit::Kilometer),
            "megameter" | "megametre" | "mm" => Ok(MetricLengthUnit::Megameter),
            "gigameter" | "gigametre" | "gm" => Ok(MetricLengthUnit::Gigameter),
            "terameter" | "terametre" | "tm" => Ok(MetricLengthUnit::Terameter),
            "petameter" | "petametre" | "pm" => Ok(MetricLengthUnit::Petameter),
            "exameter" | "exametre" | "em" => Ok(MetricLengthUnit::Exameter),
            "zettameter" | "zettametre" | "zm" => Ok(MetricLengthUnit::Zettameter),
            "yottameter" | "yottametre" | "ym" => Ok(MetricLengthUnit::Yottameter),
            _ => Err(format!(
                "Invalid unit: '{s}'. Valid units are: m, km, Mm, Gm, Tm, Pm, Em, Zm, Ym"
            )),
        }
    }
}

impl fmt::Display for MetricLengthUnit {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "{}", self.symbol())
    }
}

pub fn convert_metric_length(value: f64, from: MetricLengthUnit, to: MetricLengthUnit) -> f64 {
    let from_exp = from.exponent();
    let to_exp = to.exponent();
    let exponent = from_exp - to_exp;

    value * 10_f64.powi(exponent)
}

pub fn metric_length_conversion(value: f64, from_type: &str, to_type: &str) -> Result<f64, String> {
    let from_unit = MetricLengthUnit::from_str(from_type).map_err(|_| {
        format!(
            "Invalid 'from_type' value: '{from_type}'.\nConversion abbreviations are: m, km, Mm, Gm, Tm, Pm, Em, Zm, Ym"
        )
    })?;

    let to_unit = MetricLengthUnit::from_str(to_type).map_err(|_| {
        format!(
            "Invalid 'to_type' value: '{to_type}'.\nConversion abbreviations are: m, km, Mm, Gm, Tm, Pm, Em, Zm, Ym"
        )
    })?;

    Ok(convert_metric_length(value, from_unit, to_unit))
}
fn hash_str2(s: &str) -> u64 {
    let mut h = 0u64;
    for b in s.bytes() { h = h.wrapping_mul(31).wrapping_add(b as u64); }
    h
}

pub fn pressure_probe(seed: u64) -> u64 {
    let units = ["PA", "kpa", "Bar", "mmhg", "PSI", "atm", "xyz"];
    let u = units[(seed % 7) as usize];
    let h = match u.into_pressure_unit() {
        Ok(v) => 1000 + format!("{:?}", v).len() as u64,
        Err(_) => 7,
    };
    // String receiver variant too
    let h2 = match units[(seed.wrapping_add(1) % 7) as usize].to_string().into_pressure_unit() {
        Ok(v) => 2000 + format!("{:?}", v).len() as u64,
        Err(_) => 9,
    };
    h * 10 + h2
}

pub fn weight_probe(seed: u64) -> u64 {
    let units = ["KG", "g", "LB", "oz", "Ton", "stone", "bad"];
    let u = units[(seed % 7) as usize];
    let h = match u.into_weight_unit() {
        Ok(v) => 3000 + format!("{:?}", v).len() as u64 + seed % 3,
        Err(_) => 5,
    };
    // String receiver variant exercises the handwritten String impl too
    let h2 = match units[(seed.wrapping_add(2) % 7) as usize]
        .to_string()
        .into_weight_unit()
    {
        Ok(v) => 6000 + format!("{:?}", v).len() as u64,
        Err(_) => 11,
    };
    h * 10 + h2
}

pub fn metric_probe(seed: u64) -> u64 {
    let units = ["M", "km", "CM", "mm", "um", "mi", "ft", "xx"];
    let u = units[(seed % 8) as usize];
    match MetricLengthUnit::from_str(u) {
        Ok(v) => 4000 + format!("{:?}", v).len() as u64,
        Err(_) => 3,
    }
}
