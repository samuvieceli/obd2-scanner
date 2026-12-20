//! Manufacturer parameters: readings a car maker adds beyond the standard
//! (oil temperature, engaged gear, battery state of charge...).
//!
//! Standard live data (mode 01, [`crate::pid`]) means the same on every car.
//! Manufacturer data is read with service 0x21 or 0x22 sent to one control
//! unit, and each maker numbers it its own way, so the program needs a table
//! per car model. `tools/obdb_import.py` builds `data/maker_params.json` from
//! OBDb (<https://github.com/OBDb>, CC BY-SA 4.0). The Onix table comes from
//! the project's vehicle tests. The catalog contains read requests only: none needs
//! a diagnostic session or any other change in the control unit.
//!
//! OBDb marks each request as confirmed on real cars of some model years, or
//! not confirmed at all. [`params`] passes that on as `verified`, and the UI
//! hides unconfirmed ones unless the user asks for experimental parameters.
//! Even confirmed data may come from a car of another market with another
//! engine, so the UI always says where the data comes from.

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

use crate::elm327::{Addressing, Elm327};
use crate::pid::{PidCategory, PidMeta};
use crate::rate::ReadRate;
use crate::{ObdError, Result};

/// Prefix of every manufacturer parameter key (`mfr_corolla_eot`).
pub const KEY_PREFIX: &str = "mfr_";

#[derive(Debug, Deserialize)]
struct Catalog {
    models: Vec<Model>,
}

#[derive(Debug, Deserialize)]
struct Model {
    id: String,
    make: String,
    model: String,
    commands: Vec<Command>,
    /// A curated model is offered only for years confirmed by the sources.
    required_years: Option<Years>,
    /// Model years described by other OBDb files (another generation of
    /// the car): the data here is not confirmed for them.
    #[serde(default)]
    other_years: Vec<(u16, u16)>,
    /// Engine route: the unit that answers the standard live data too, so
    /// every live reading of this car can go through its address (see
    /// [`live_route`]). Set only after a car test showed it.
    live_route: Option<RouteSpec>,
}

#[derive(Debug, Deserialize)]
struct RouteSpec {
    hdr: String,
    rax: Option<String>,
}

/// Model years, as OBDb writes them: a range (`from`..=`to`), the years
/// outside it when `from` > `to`, and single `years`.
#[derive(Debug, Default, Deserialize)]
struct Years {
    from: Option<u16>,
    to: Option<u16>,
    #[serde(default)]
    years: Vec<u16>,
}

impl Years {
    /// Same rule as OBDb's own tools (`Filter.matches`).
    fn matches(&self, year: u16) -> bool {
        let range = match (self.from, self.to) {
            // A single year (from == to) is that year only, not every year.
            (Some(f), Some(t)) if f <= t => (f..=t).contains(&year),
            (Some(f), Some(t)) => year >= f || year <= t,
            (None, Some(t)) => year <= t,
            (Some(f), None) => year >= f,
            (None, None) => false,
        };
        range || self.years.contains(&year)
    }

    /// Explicit model years that can be listed in the UI (bounded `from..=to`
    /// plus `years`, excluding invalid `0`, sorted and deduplicated).
    fn explicit_years(&self) -> Vec<u16> {
        let mut out: Vec<u16> = self.years.iter().copied().filter(|&y| y > 0).collect();
        if let (Some(f), Some(t)) = (self.from, self.to)
            && f > 0
            && f <= t
            && t - f <= 100
        {
            out.extend(f..=t);
        }
        out.sort_unstable();
        out.dedup();
        out
    }
}

/// One request and the parameters its answer carries.
#[derive(Debug, Deserialize)]
struct Command {
    /// Request header: `7E0` (11-bit) or `DA10` (29-bit, sender F1 added).
    hdr: String,
    /// Answer address; missing = the usual one for the header.
    rax: Option<String>,
    svc: u8,
    /// Identifier after the service, hex (`1002` for 22 1002).
    id: String,
    #[serde(default)]
    fc: bool,
    /// Never confirmed on a real car.
    #[serde(default)]
    dbg: bool,
    /// Model years in which it is still unconfirmed.
    dbg_years: Option<Years>,
    /// Model years it applies to (missing = all).
    years: Option<Years>,
    signals: Vec<Signal>,
}

#[derive(Debug, Deserialize)]
struct Signal {
    key: String,
    name: String,
    name_pt: String,
    description: Option<String>,
    description_pt: Option<String>,
    group: String,
    unit: String,
    /// First bit, counted from the most significant bit of the first data
    /// byte after the echo.
    bix: usize,
    len: usize,
    #[serde(default)]
    sign: bool,
    /// Bytes in little-endian order.
    #[serde(default)]
    blsb: bool,
    #[serde(default = "one")]
    factor: f64,
    #[serde(default)]
    add: f64,
    min: f64,
    max: f64,
    nullmin: Option<f64>,
    nullmax: Option<f64>,
    states: Option<Vec<State>>,
    /// Reading band (`fast`, `medium`, `slow`, `very_slow`); missing =
    /// automatic, from the unit and the key (see [`crate::rate`]).
    rate: Option<String>,
    /// Pause of a `very_slow` band, in seconds (default 30).
    rate_s: Option<u16>,
}

fn one() -> f64 {
    1.0
}

impl Signal {
    fn name_for(&self, pt: bool) -> String {
        // The upstream Civic file gives both fields the same label. Their bit
        // positions are documented, but the meaning of the second is ambiguous.
        if matches!(
            self.key.as_str(),
            "mfr_civic_cell_max_soc" | "mfr_civic_cell_min_soc"
        ) {
            let field = if self.bix == 584 { 1 } else { 2 };
            return if pt {
                format!("Estado de carga das células da bateria de tração – campo {field}")
            } else {
                format!("Traction battery cell state of charge – field {field}")
            };
        }

        if pt {
            let name = self
                .name_pt
                .replace(" na lenta,", " em marcha lenta,")
                .replace(" de ar secundário 2 ", " de ar secundário ");
            if name.starts_with("Ciclo ")
                && self.unit == "%"
                && self.name.to_ascii_lowercase().contains("duty")
            {
                name.replacen("Ciclo ", "Ciclo de trabalho ", 1)
            } else {
                name
            }
        } else {
            self.name
                .replace(",,", ",")
                .replace("monitor_avail", "monitor available")
                .replace("monitor_incmpl", "monitor incomplete")
                .replace("2nd air monitor", "Secondary air monitor")
                .replace("O2S heater monitor", "O2 sensor heater monitor")
                .replace("O2S monitor", "O2 sensor monitor")
                .replace("12V battery", "12 V battery")
                .replace("motor DUTY", "motor duty cycle")
        }
    }

    fn description_for(&self, pt: bool) -> Option<String> {
        let from_data = if pt {
            &self.description_pt
        } else {
            &self.description
        };
        if from_data.is_some() {
            return from_data.clone();
        }
        let (pt_text, en_text) = match self.name.as_str() {
            "Engine oil temperature" => (
                "Temperatura do óleo lubrificante informada pela central do motor.",
                "Engine lubricating oil temperature as reported by the ECU.",
            ),
            "Engine oil pressure" => (
                "Pressão do óleo no circuito de lubrificação do motor.",
                "Oil pressure in the engine lubrication circuit.",
            ),
            "Transmission fluid temperature" => (
                "Temperatura do fluido do câmbio informada pela central.",
                "Transmission fluid temperature reported by the control unit.",
            ),
            "Current gear" => (
                "Marcha engatada conforme o estado informado pela central.",
                "Gear engaged as reported by the control unit.",
            ),
            "A/F heater duty bank 1 sensor 1" => (
                "Ciclo de trabalho do aquecedor da sonda de relação ar-combustível do banco 1, sensor 1.",
                "Heater duty cycle for the bank 1, sensor 1 air–fuel ratio sensor.",
            ),
            "Diesel particulate filter differential pressure" => (
                "Diferença entre as pressões antes e depois do filtro de partículas. Varia com o fluxo de gases.",
                "Pressure drop across the diesel particulate filter. It varies with exhaust flow.",
            ),
            "Fuel rail pressure" => (
                "Pressão no rail que alimenta os bicos injetores.",
                "Pressure in the rail that supplies the fuel injectors.",
            ),
            "High voltage battery cells, max state of charge"
                if self.key.starts_with("mfr_civic_cell_") =>
            {
                (
                    "Canal de estado de carga das células da bateria de tração. Os dois campos têm o mesmo nome na base de origem. Use o bit para distinguir as leituras.",
                    "Traction battery cell state-of-charge channel. The source labels both fields alike. Use the bit position to distinguish the readings.",
                )
            }
            _ => return None,
        };
        Some(if pt { pt_text } else { en_text }.into())
    }
}

/// A named raw value (on/off, a gear...). `word` is a fixed meaning the UI
/// translates (`on`, `off`, `yes`, `no`); otherwise `en`/`pt` name it.
#[derive(Debug, Clone, Deserialize, Serialize)]
pub struct State {
    pub raw: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub word: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub en: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub pt: Option<String>,
}

fn catalog() -> &'static Catalog {
    static DB: OnceLock<Catalog> = OnceLock::new();
    DB.get_or_init(|| {
        let mut catalog: Catalog = serde_json::from_str(include_str!("../data/maker_params.json"))
            .expect("maker_params.json is valid");
        catalog.models.push(
            serde_json::from_str(include_str!("../data/maker_rav4_hybrid.json"))
                .expect("maker_rav4_hybrid.json is valid"),
        );
        catalog.models.push(
            serde_json::from_str(include_str!("../data/maker_chevrolet_onix.json"))
                .expect("maker_chevrolet_onix.json is valid"),
        );
        catalog
    })
}

/// Key -> (model, command, signal) indexes.
fn index() -> &'static HashMap<&'static str, (usize, usize, usize)> {
    static INDEX: OnceLock<HashMap<&'static str, (usize, usize, usize)>> = OnceLock::new();
    INDEX.get_or_init(|| {
        let mut map = HashMap::new();
        for (m, model) in catalog().models.iter().enumerate() {
            for (c, cmd) in model.commands.iter().enumerate() {
                for (s, sig) in cmd.signals.iter().enumerate() {
                    map.insert(sig.key.as_str(), (m, c, s));
                }
            }
        }
        map
    })
}

/// A car model with manufacturer data, for the model list.
#[derive(Debug, Clone, Serialize)]
pub struct ModelInfo {
    pub id: String,
    pub make: String,
    pub model: String,
    pub params: usize,
    /// Parameters confirmed on a real car in some model year.
    pub verified: usize,
    #[serde(skip_serializing_if = "Vec::is_empty")]
    pub required_years: Vec<u16>,
}

pub fn models() -> Vec<ModelInfo> {
    catalog()
        .models
        .iter()
        .map(|m| ModelInfo {
            id: m.id.clone(),
            make: m.make.clone(),
            model: m.model.clone(),
            params: m.commands.iter().map(|c| c.signals.len()).sum(),
            verified: m
                .commands
                .iter()
                .filter(|c| !c.dbg)
                .map(|c| c.signals.len())
                .sum(),
            required_years: m
                .required_years
                .as_ref()
                .map_or_else(Vec::new, Years::explicit_years),
        })
        .collect()
}

/// One manufacturer parameter, described for the UI.
#[derive(Debug, Clone, Serialize)]
pub struct MakerParam {
    pub key: String,
    pub name: String,
    pub service: u8,
    pub identifier: String,
    pub header: String,
    pub request_group: usize,
    pub bit: usize,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub description: Option<String>,
    /// OBDb group (`Engine`, `Transmission`, `Battery`...); the UI names it.
    pub group: String,
    pub unit: String,
    pub min: f64,
    pub max: f64,
    /// Confirmed on a real car (in this model year, when it is known).
    pub verified: bool,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub states: Option<Vec<State>>,
}

/// Parameters of a model, for `year` when known (requests made for other
/// years are left out). `lang` "pt-BR" gives Portuguese names, anything
/// else English.
pub fn params(model_id: &str, year: Option<u16>, lang: &str) -> Vec<MakerParam> {
    let Some(model) = catalog().models.iter().find(|m| m.id == model_id) else {
        return Vec::new();
    };
    if model
        .required_years
        .as_ref()
        .is_some_and(|years| !year.is_some_and(|y| years.matches(y)))
    {
        return Vec::new();
    }
    let pt = lang.starts_with("pt");
    let other_generation = year.is_some_and(|y| {
        model
            .other_years
            .iter()
            .any(|&(from, to)| (from..=to).contains(&y))
    });
    let mut out = Vec::new();
    for (request_group, cmd) in model.commands.iter().enumerate() {
        if let (Some(y), Some(years)) = (year, &cmd.years)
            && !years.matches(y)
        {
            continue;
        }
        let verified = !cmd.dbg
            && !other_generation
            && match (year, &cmd.dbg_years) {
                (Some(y), Some(d)) => !d.matches(y),
                _ => true,
            };
        for s in &cmd.signals {
            out.push(MakerParam {
                key: s.key.clone(),
                service: cmd.svc,
                identifier: cmd.id.clone(),
                header: if cmd.hdr.len() == 4 {
                    format!("18{}F1", cmd.hdr)
                } else {
                    cmd.hdr.clone()
                },
                request_group,
                bit: s.bix,
                name: s.name_for(pt),
                description: s.description_for(pt),
                group: s.group.clone(),
                unit: s.unit.clone(),
                min: s.min,
                max: s.max,
                verified,
                states: s.states.clone(),
            });
        }
    }
    out
}

/// Description for recordings, so a saved file keeps the unit and range.
pub fn meta(key: &str) -> Option<PidMeta> {
    let (s, _) = find(key)?;
    Some(PidMeta {
        pid: 0,
        key: s.key.clone(),
        unit: s.unit.clone(),
        min: s.min,
        max: s.max,
        category: PidCategory::Vehicle,
    })
}

fn find(key: &str) -> Option<(&'static Signal, &'static Command)> {
    let &(m, c, s) = index().get(key)?;
    let cmd = &catalog().models[m].commands[c];
    Some((&cmd.signals[s], cmd))
}

/// How often `key` is read while polling; `None` when it is not a
/// manufacturer parameter.
pub fn read_rate(key: &str) -> Option<ReadRate> {
    let (s, _) = find(key)?;
    Some(
        s.rate
            .as_deref()
            .and_then(|name| ReadRate::from_name(name, s.rate_s))
            .unwrap_or_else(|| crate::rate::guess_maker(&s.key, &s.unit)),
    )
}

/// The request that reads `key`. Keys read by the same request share it,
/// so they are asked for once per cycle.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct RequestId(usize, usize);

pub fn request_of(key: &str) -> Option<RequestId> {
    index().get(key).map(|&(m, c, _)| RequestId(m, c))
}

/// Request defined by the installed catalogue. Older sessions do not record
/// that their manufacturer values were collected with this exact request.
pub fn catalog_request(key: &str) -> Option<(u8, &'static str)> {
    let (_, command) = find(key)?;
    Some((command.svc, command.id.as_str()))
}

pub fn sender_of(RequestId(model, command): RequestId) -> Option<u32> {
    let address = catalog()
        .models
        .get(model)?
        .commands
        .get(command)?
        .addressing();
    u32::from_str_radix(&address.receive, 16).ok()
}

impl Command {
    fn addressing(&self) -> Addressing {
        address(&self.hdr, self.rax.as_deref(), self.fc)
    }
}

/// Address of a request header as the catalogue writes it.
fn address(hdr: &str, rax: Option<&str>, fc: bool) -> Addressing {
    if hdr.len() == 3 {
        let receive = rax.map(str::to_owned).unwrap_or_else(|| {
            let id = u16::from_str_radix(hdr, 16).unwrap_or(0x7E0);
            format!("{:03X}", id + 8)
        });
        return Addressing {
            header: hdr.to_owned(),
            receive,
            flow_control: fc,
        };
    }
    // 29-bit: "DA10" -> header DA10F1, answer 18DAF110 (or the rax).
    let receive = match rax {
        Some(r) if r.len() == 8 => r.to_string(),
        Some(r) if r.len() == 6 => format!("18{r}"),
        Some(r) => format!("18DAF1{r:0>2}"),
        None => format!("18DAF1{}", &hdr[2..]),
    };
    Addressing {
        header: format!("{hdr}F1"),
        receive,
        flow_control: fc,
    }
}

/// Engine route for these live keys: when one of them belongs to a model
/// whose data names one (`live_route`, from a car test), the address every
/// live reading of that car may go through. `None` = the usual broadcast.
pub fn live_route(keys: &[String]) -> Option<Addressing> {
    keys.iter()
        .filter_map(|key| request_of(key))
        .find_map(|RequestId(m, _)| catalog().models.get(m)?.live_route.as_ref())
        .map(|r| address(&r.hdr, r.rax.as_deref(), false))
}

/// Reads one request and returns `(key, value)` for each of `keys` that it
/// carries and that has a valid value. A request that answers with too few
/// bytes, or a value on a "no value" bound, leaves that key out.
pub fn read(elm: &mut Elm327, request: RequestId, keys: &[String]) -> Result<Vec<(String, f64)>> {
    let RequestId(m, c) = request;
    let cmd = catalog()
        .models
        .get(m)
        .and_then(|model| model.commands.get(c))
        .ok_or(ObdError::Parse("unknown manufacturer request".into()))?;
    let id = (0..cmd.id.len())
        .step_by(2)
        .map(|i| u8::from_str_radix(&cmd.id[i..i + 2], 16))
        .collect::<std::result::Result<Vec<u8>, _>>()
        .map_err(|_| ObdError::Parse(format!("bad identifier {}", cmd.id)))?;
    let data = elm.read_manufacturer(&cmd.addressing(), cmd.svc, &id)?;
    Ok(cmd
        .signals
        .iter()
        .filter(|s| keys.contains(&s.key))
        .filter_map(|s| decode(s, &data).map(|v| (s.key.clone(), v)))
        .collect())
}

/// Value of a signal in the answer data (OBDb's `Scaling.decode_value`).
fn decode(s: &Signal, data: &[u8]) -> Option<f64> {
    let raw = bits(data, s.bix, s.len, s.blsb)?;
    if s.states.is_some() {
        return Some(raw as f64);
    }
    let scaled_raw = if s.sign {
        let shift = 64 - s.len;
        (((raw << shift) as i64) >> shift) as f64
    } else {
        raw as f64
    };
    // min/max are only the gauge range: a value outside it is shown as it
    // is (clamping made a garbage or real out-of-range reading look normal).
    let v = scaled_raw * s.factor + s.add;
    if s.nullmin.is_some_and(|n| v <= n + f64::EPSILON)
        || s.nullmax.is_some_and(|n| v >= n - f64::EPSILON)
    {
        return None;
    }
    let rounded = (v * 1000.0).round() / 1000.0;
    Some(if rounded.is_finite() { rounded } else { v })
}

/// `len` bits from bit `start` (bit 0 = most significant bit of byte 0).
/// With `lsb_first`, the bytes holding the value are read in reverse order.
fn bits(data: &[u8], start: usize, len: usize, lsb_first: bool) -> Option<u64> {
    if len == 0 || len > 64 || start + len > data.len() * 8 {
        return None;
    }
    if lsb_first && len > 8 {
        let first = start / 8;
        let end_byte = (start + len).div_ceil(8);
        let span = end_byte - first;
        let rev_len = len.div_ceil(8).min(data.len() - first);
        let mut buf = [0u8; 9];
        buf[..span].copy_from_slice(&data[first..end_byte]);
        buf[..rev_len].reverse();
        let offset = start % 8;
        let mut v = 0u64;
        for i in offset..offset + len {
            let bit = (buf[i / 8] >> (7 - i % 8)) & 1;
            v = (v << 1) | bit as u64;
        }
        return Some(v);
    }
    let mut v = 0u64;
    for i in start..start + len {
        let bit = (data[i / 8] >> (7 - i % 8)) & 1;
        v = (v << 1) | bit as u64;
    }
    Some(v)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn catalog_loads_and_keys_are_unique() {
        let total: usize = models().iter().map(|m| m.params).sum();
        assert!(total > 1000, "{total}");
        assert_eq!(index().len(), total, "duplicate keys");
        assert!(index().keys().all(|k| k.starts_with(KEY_PREFIX)));
    }

    #[test]
    fn only_read_services() {
        for m in &catalog().models {
            for c in &m.commands {
                assert!(matches!(c.svc, 0x21 | 0x22), "{} {}", m.id, c.id);
                assert!(matches!(c.hdr.len(), 3 | 4));
            }
        }
    }

    #[test]
    fn catalog_data_is_well_formed() {
        // A bad entry would make `read` fail or panic on the car (an odd
        // identifier is cut in the middle of a byte).
        let hex = |t: &str| !t.is_empty() && t.bytes().all(|b| b.is_ascii_hexdigit());
        for m in &catalog().models {
            for c in &m.commands {
                let at = format!("{} {}", m.id, c.id);
                assert!(hex(&c.id) && c.id.len() % 2 == 0, "{at}");
                assert!(hex(&c.hdr), "{at}");
                assert!(c.rax.as_deref().is_none_or(hex), "{at}");
                for sig in &c.signals {
                    assert!((1..=64).contains(&sig.len), "{at} {}", sig.key);
                    assert!(
                        sig.factor.is_finite() && sig.add.is_finite(),
                        "{at} {}",
                        sig.key
                    );
                    assert!(crate::session::is_param_name(&sig.key), "{}", sig.key);
                    // A misspelt band would silently fall back to automatic.
                    assert!(
                        sig.rate
                            .as_deref()
                            .is_none_or(|r| ReadRate::from_name(r, sig.rate_s).is_some()),
                        "{at} {}",
                        sig.key
                    );
                    assert!(sig.rate_s.is_none() || sig.rate.as_deref() == Some("very_slow"));
                }
            }
        }
    }

    #[test]
    fn bit_extraction() {
        // Peugeot 208 engine speed: 62 D4 00 | 02 EC -> 748 rpm (OBDb test).
        assert_eq!(bits(&[0x02, 0xEC], 0, 16, false), Some(748));
        assert_eq!(bits(&[0b1010_0000], 0, 3, false), Some(0b101));
        assert_eq!(bits(&[0x00, 0b0001_0000], 11, 1, false), Some(1));
        assert_eq!(bits(&[0x34, 0x12], 0, 16, true), Some(0x1234));
        assert_eq!(
            bits(&[0x78, 0x56, 0x34, 0x12], 0, 32, true),
            Some(0x1234_5678)
        );
        // Unaligned lsb_first spanning into an extra trailing byte.
        assert_eq!(bits(&[0x11, 0x22, 0x33], 4, 16, true), Some(0x2113));
        assert_eq!(bits(&[0x01], 0, 16, false), None);
        assert_eq!(bits(&[0x01, 0x02], 0, 0, false), None);
        assert_eq!(bits(&[0x01; 9], 0, 65, false), None);
    }

    #[test]
    fn decodes_like_obdb() {
        // Peugeot 208 speed, OBDb test: 688 05 62 D4 02 00 FD -> 1.97656 km/h.
        let speed = find("mfr_208_vss_6a8").unwrap().0;
        assert_eq!(decode(speed, &[0x00, 0xFD]), Some(1.977));
        assert_eq!(decode(speed, &[0x00, 0x00]), Some(0.0));
    }

    #[test]
    fn only_the_onix_has_an_engine_route() {
        let onix = live_route(&["rpm".into(), "mfr_onix_boost".into()]).expect("Onix route");
        assert_eq!(onix.header, "DA11F1");
        assert_eq!(onix.receive, "18DAF111");
        assert!(!onix.flow_control);
        assert!(live_route(&["rpm".into(), "speed".into()]).is_none());
        let others: Vec<String> = index()
            .keys()
            .filter(|key| !key.starts_with("mfr_onix_"))
            .map(|key| key.to_string())
            .collect();
        assert!(live_route(&others).is_none());
    }

    #[test]
    fn onix_oil_temperature_requires_the_verified_model_year() {
        let model = "chevrolet-onix-br";
        for year in [None, Some(2021), Some(2023)] {
            assert!(params(model, year, "pt-BR").is_empty());
        }
        let readings = params(model, Some(2022), "pt-BR");
        assert_eq!(readings.len(), 23);
        let oil = &readings[0];
        assert!(oil.verified);
        assert_eq!(oil.name, "Temperatura do óleo do motor");
        assert_eq!(oil.unit, "°C");
        assert_eq!(oil.header, "18DA11F1");
        let signal = find(&oil.key).unwrap().0;
        assert_eq!(decode(signal, &[]), None);
        assert_eq!(decode(signal, &[0x40]), Some(24.0));
        assert_eq!(decode(signal, &[0x78]), Some(80.0));
    }

    /// Readings found by the discovery trip of 2026-12-09: the ones checked
    /// against standard PIDs or the dashboard are normal, the rest experimental.
    #[test]
    fn onix_discovery_readings_decode_the_recorded_answers() {
        let readings = params("chevrolet-onix-br", Some(2022), "pt-BR");
        let verified: Vec<&str> = readings
            .iter()
            .filter(|p| p.verified)
            .map(|p| p.identifier.as_str())
            .collect();
        assert_eq!(
            verified,
            [
                "005C", "1141", "11A1", "3201", "009D", "4DC0", "1940", "281F", "1564", "20E3",
                "328A", "12C3", "0062", "009E"
            ]
        );
        assert!(
            readings
                .iter()
                .all(|p| p.service == 0x22 && p.description.is_some())
        );
        for p in &readings {
            // 1940 comes from the engine unit too (same value in the car
            // test), so only the transmission-only readings need its address.
            let unit = if ["280D", "281F"].contains(&p.identifier.as_str()) {
                "18DA18F1"
            } else {
                "18DA11F1"
            };
            assert_eq!(p.header, unit, "{}", p.key);
        }
        // Answers recorded on the car, with the value they mean.
        for (key, data, value) in [
            ("mfr_onix_ignition_voltage", &[0x79][..], 12.1),
            ("mfr_onix_time_since_start", &[0x0A, 0x74], 2676.0),
            ("mfr_onix_gear", &[0x06], 6.0),
            ("mfr_onix_fuel_flow", &[0x00, 0xD0, 0x00, 0xD0], 4.16),
            ("mfr_onix_oil_life", &[0xDA], 85.49),
            ("mfr_onix_trans_temp", &[0x41], 25.0),
            ("mfr_onix_ac_pressure", &[0x29], 569.9),
            ("mfr_onix_boost", &[0x2B, 0x86], 111.42),
            ("mfr_onix_intake_pressure_desired", &[0x17, 0xD6], 61.02),
            ("mfr_onix_injection_time", &[0x00, 0x7B], 1.845),
            ("mfr_onix_air_filter_life", &[0x00, 0x50], 80.0),
            ("mfr_onix_misfire_cyl3", &[0x00, 0x04], 4.0),
            // Recorded in the 2026-12-09 drive: 0x87 is 10 % of 159 Nm.
            ("mfr_onix_torque", &[0x87], 15.9),
            ("mfr_onix_torque_demand", &[0x7D], 0.0),
            ("mfr_onix_exhaust_flow", &[0x00, 0x27], 7.8),
            // Recorded in the 2026-12-11 parked tests: R engaged / not.
            ("mfr_onix_reverse", &[0x3F], 63.0),
            ("mfr_onix_reverse", &[0xBF], 191.0),
            ("mfr_onix_fan", &[0xFF], 255.0),
        ] {
            let got = decode(find(key).unwrap().0, data).unwrap();
            assert!((got - value).abs() < 0.01, "{key}: {got} != {value}");
        }
    }

    #[test]
    fn rav4_readings_require_a_confirmed_model_year() {
        let model = "toyota-rav4-hybrid-xa50";
        assert!(params(model, None, "pt-BR").is_empty());
        assert!(params(model, Some(2024), "pt-BR").is_empty());
        for year in [2023, 2025] {
            let readings = params(model, Some(year), "pt-BR");
            assert_eq!(readings.len(), 9);
            assert!(
                readings
                    .iter()
                    .all(|p| p.verified && p.description.is_some() && p.service == 0x22)
            );
            let voltage = readings
                .iter()
                .find(|p| p.key == "mfr_rav4hybrid_hvbat_v")
                .unwrap();
            assert_eq!(voltage.name, "Tensão da bateria de tração");
            assert_eq!(
                (
                    voltage.header.as_str(),
                    voltage.identifier.as_str(),
                    voltage.bit
                ),
                ("7D2", "1F9A", 16)
            );
        }
    }

    #[test]
    fn rav4_readings_use_documented_offsets_and_scales() {
        let check = |key, payload: &[u8]| decode(find(key).unwrap().0, payload);
        assert_eq!(check("mfr_rav4hybrid_eop", &[0x05, 0x00]), Some(100.0));
        assert_eq!(check("mfr_rav4hybrid_12v_c", &[0x71, 0xDA]), Some(-13.817));
        assert_eq!(check("mfr_rav4hybrid_12v_t", &[0x02, 0x3B]), Some(17.1));
        let wheels = [0x80, 0xFF, 0x80, 0xEE, 0x80, 0xDD, 0x80, 0xCC];
        for (key, v) in [
            ("mfr_rav4hybrid_fr_wheel_vss", 2.55),
            ("mfr_rav4hybrid_fl_wheel_vss", 2.38),
            ("mfr_rav4hybrid_rr_wheel_vss", 2.21),
            ("mfr_rav4hybrid_rl_wheel_vss", 2.04),
        ] {
            assert_eq!(check(key, &wheels), Some(v));
        }
        let hv = [0, 0, 0x3C, 0xC0, 0xFF, 0x85];
        assert_eq!(check("mfr_rav4hybrid_hvbat_v", &hv), Some(243.0));
        assert_eq!(check("mfr_rav4hybrid_hvbat_c", &hv), Some(-12.3));
        assert_eq!(check("mfr_rav4hybrid_hvbat_c", &hv[..4]), None);
    }

    /// Checks the decoder against every answer recorded in OBDb's own tests.
    /// Run with `OBDB_CASES=cases.json cargo test -- --ignored`, where the
    /// file is a list of `{key, data (hex after the echo), expected}`.
    #[test]
    #[ignore]
    fn obdb_recorded_answers() {
        #[derive(Deserialize)]
        struct Case {
            key: String,
            data: String,
            expected: f64,
        }
        let path = std::env::var("OBDB_CASES").expect("OBDB_CASES");
        let cases: Vec<Case> =
            serde_json::from_str(&std::fs::read_to_string(path).unwrap()).unwrap();
        let mut wrong = Vec::new();
        for c in &cases {
            let data: Vec<u8> = (0..c.data.len())
                .step_by(2)
                .map(|i| u8::from_str_radix(&c.data[i..i + 2], 16).unwrap())
                .collect();
            let (sig, _) = find(&c.key).unwrap();
            if data.len() * 8 < sig.bix + sig.len {
                continue; // a short answer: the program shows no value
            }
            // Expected values are already converted to the program's units.
            let got = decode(sig, &data);
            let ok = got
                .is_some_and(|v| (v - c.expected).abs() <= 0.01_f64.max(c.expected.abs() * 1e-3));
            if !ok {
                wrong.push(format!(
                    "{} {} expected {} got {:?}",
                    c.key, c.data, c.expected, got
                ));
            }
        }
        assert!(
            wrong.is_empty(),
            "{} of {} wrong:\n{}",
            wrong.len(),
            cases.len(),
            wrong[..wrong.len().min(30)].join("\n")
        );
    }

    #[test]
    fn signed_values() {
        let s = Signal {
            key: String::new(),
            name: String::new(),
            name_pt: String::new(),
            description: None,
            description_pt: None,
            group: String::new(),
            unit: "°C".into(),
            bix: 0,
            len: 8,
            sign: true,
            blsb: false,
            factor: 1.0,
            add: 0.0,
            min: -40.0,
            max: 215.0,
            nullmin: None,
            nullmax: None,
            states: None,
            rate: None,
            rate_s: None,
        };
        assert_eq!(decode(&s, &[0xF6]), Some(-10.0));
        assert_eq!(decode(&s, &[0x7F]), Some(127.0));
    }

    #[test]
    fn year_filters_follow_obdb() {
        let window = Years {
            from: Some(2015),
            to: Some(2019),
            years: vec![],
        };
        assert!(window.matches(2017) && !window.matches(2020));
        // from > to: the years outside, e.g. still unconfirmed except 2021.
        let outside = Years {
            from: Some(2022),
            to: Some(2020),
            years: vec![],
        };
        assert!(outside.matches(2019) && outside.matches(2023) && !outside.matches(2021));
        let single = Years {
            from: None,
            to: None,
            years: vec![2024],
        };
        assert!(single.matches(2024) && !single.matches(2023));
        assert_eq!(window.explicit_years(), vec![2015, 2016, 2017, 2018, 2019]);
        assert!(outside.explicit_years().is_empty());
        assert_eq!(
            (Years {
                from: Some(2020),
                to: Some(2021),
                years: vec![2023, 0, 2021],
            })
            .explicit_years(),
            vec![2020, 2021, 2023]
        );
    }

    #[test]
    fn verified_depends_on_model_year() {
        // The Peugeot 208 data was confirmed on a 2021 car only.
        let speed = |year, lang| {
            params("peugeot-208", year, lang)
                .into_iter()
                .find(|p| p.key == "mfr_208_vss_6a8")
                .unwrap()
        };
        assert!(speed(Some(2021), "pt-BR").verified);
        assert!(!speed(Some(2016), "pt-BR").verified);
        assert!(speed(None, "pt-BR").verified);
        // Ford Ranger: OBDb describes the 2005-2018 generation in another file.
        let ranger = |year| {
            params("ford-ranger", year, "en-US")
                .iter()
                .filter(|p| p.verified)
                .count()
        };
        assert!(ranger(Some(2022)) > 0);
        assert_eq!(ranger(Some(2015)), 0);
        assert_eq!(speed(None, "pt-BR").name, "Velocidade do veículo");
        assert_eq!(speed(None, "en-US").name, "Vehicle speed");
    }

    #[test]
    fn addressing_11_and_29_bit() {
        let cmd = |hdr: &str, rax: Option<&str>| Command {
            hdr: hdr.into(),
            rax: rax.map(Into::into),
            svc: 0x22,
            id: "1002".into(),
            fc: false,
            dbg: false,
            dbg_years: None,
            years: None,
            signals: vec![],
        };
        let a = cmd("7E0", None).addressing();
        assert_eq!((a.header.as_str(), a.receive.as_str()), ("7E0", "7E8"));
        let a = cmd("6A8", Some("688")).addressing();
        assert_eq!(a.receive, "688");
        let a = cmd("DA10", Some("10")).addressing();
        assert_eq!(
            (a.header.as_str(), a.receive.as_str()),
            ("DA10F1", "18DAF110")
        );
        let a = cmd("DA0E", None).addressing();
        assert_eq!(a.receive, "18DAF10E");
    }

    #[test]
    fn metas_for_recordings() {
        let m = meta("mfr_208_vss_6a8").unwrap();
        assert_eq!(m.unit, "km/h");
        assert!(meta("rpm").is_none());
    }

    #[test]
    fn b1_sign_extension_and_unsigned_64bit_boundaries() {
        let make_sig = |len: usize, sign: bool| Signal {
            key: String::new(),
            name: String::new(),
            name_pt: String::new(),
            description: None,
            description_pt: None,
            group: String::new(),
            unit: String::new(),
            bix: 0,
            len,
            sign,
            blsb: false,
            factor: 1.0,
            add: 0.0,
            min: 0.0,
            max: 0.0,
            nullmin: None,
            nullmax: None,
            states: None,
            rate: None,
            rate_s: None,
        };
        // 1-bit signed: 1 -> -1, 0 -> 0; 1-bit unsigned: 1 -> 1.
        assert_eq!(decode(&make_sig(1, true), &[0x80]), Some(-1.0));
        assert_eq!(decode(&make_sig(1, true), &[0x00]), Some(0.0));
        assert_eq!(decode(&make_sig(1, false), &[0x80]), Some(1.0));

        // 63-bit signed min (-2^62) and -1 without shift overflow.
        let min_63 = (1u64 << 63).to_be_bytes(); // top bit of 63-bit field at bit 0 -> bit 63 of u64
        assert_eq!(
            decode(&make_sig(63, true), &min_63),
            Some(-(1i64 << 62) as f64)
        );
        let neg_one_63 = [0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFF, 0xFE];
        assert_eq!(decode(&make_sig(63, true), &neg_one_63), Some(-1.0));

        // 64-bit signed (-1, i64::MIN) vs 64-bit unsigned (u64::MAX must stay positive!).
        assert_eq!(decode(&make_sig(64, true), &[0xFF; 8]), Some(-1.0));
        assert_eq!(
            decode(&make_sig(64, true), &i64::MIN.to_be_bytes()),
            Some(i64::MIN as f64)
        );
        let unsigned_max = decode(&make_sig(64, false), &[0xFF; 8]).unwrap();
        assert!(unsigned_max > 0.0 && (unsigned_max - u64::MAX as f64).abs() < 1e6);
    }
}
