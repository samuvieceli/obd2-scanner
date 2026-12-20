//! Diagnostic Trouble Codes (DTC): decoding and descriptions.
//!
//! Descriptions:
//! * `data/dtc_descriptions.json`: generic codes. Common ones in English and
//!   Brazilian Portuguese; the rest in English, imported from pyOBD
//!   (github.com/alexfare/pyobd, GPL-2.0-or-later).
//!   Portuguese (pt-BR) texts for most of them come from AndrOBD
//!   (github.com/fr3ts0n/AndrOBD, GPL-3.0); the most common ~150 were
//!   written for this project.
//!   About 6,250 newer codes (SAE J2012 2016+ titles) come from OBDex
//!   (github.com/foerbsnavi/OBDex, data CC0-1.0). Their Portuguese texts were
//!   written for this project; hybrid/electric charging codes (P0Axx-P0Fxx,
//!   P2Axx-P2Fxx) also have Portuguese since 2026-11.
//!   The newer SAE body codes B3A00-B3A5B come from DTC Database
//!   (github.com/Wal33D/dtc-database, MIT), with Portuguese texts written
//!   for this project (`tools/dtc_database_import.py`).
//!   Reviewed in 2026-11 against OBDex (`tools/dtc_review.py`): English
//!   "reserved" texts updated, bank/sensor added, wrong Portuguese fixed and,
//!   for body/chassis codes whose sources disagree, both meanings shown.
//! * `data/dtc_brands_pt.json`: Portuguese text of every code of `dtc_brands.json` (same shape).
//! * `data/dtc_brands.json`: manufacturer-specific codes per brand (English),
//!   imported from Libre Diagnostic
//!   (github.com/Libre-Diagnosctic/libre-automotive-diagnostic, AGPL-3.0),
//!   plus the Chevrolet (GM) table and extra codes for Volkswagen, Ford,
//!   Honda, Kia, Mazda, Nissan and Toyota from DTC Database (MIT). Texts
//!   already in the tables were kept.
//!
//! Codes in neither file still get a description of the affected system,
//! derived from the code structure (SAE J2012).

use std::collections::HashMap;
use std::sync::OnceLock;

use serde::{Deserialize, Serialize};

/// A trouble code such as `P0301`.
#[derive(Debug, Clone, PartialEq, Eq, Hash, Serialize, Deserialize)]
pub struct Dtc(pub String);

impl std::fmt::Display for Dtc {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str(&self.0)
    }
}

/// Decodes two bytes into a code. `0000` (padding) returns `None`.
pub fn decode_dtc(a: u8, b: u8) -> Option<Dtc> {
    if a == 0 && b == 0 {
        return None;
    }
    let letter = ['P', 'C', 'B', 'U'][(a >> 6) as usize];
    Some(Dtc(format!(
        "{letter}{}{:X}{:02X}",
        (a >> 4) & 0x03,
        a & 0x0F,
        b
    )))
}

/// Encodes a code back into two bytes (used by the simulator).
pub fn encode_dtc(code: &str) -> Option<[u8; 2]> {
    let c = code.as_bytes();
    if c.len() != 5 {
        return None;
    }
    let letter = match c[0].to_ascii_uppercase() {
        b'P' => 0u8,
        b'C' => 1,
        b'B' => 2,
        b'U' => 3,
        _ => return None,
    };
    let d1 = (c[1] as char).to_digit(4)? as u8;
    let d2 = (c[2] as char).to_digit(16)? as u8;
    if !c[3].is_ascii_hexdigit() || !c[4].is_ascii_hexdigit() {
        return None;
    }
    let b = u8::from_str_radix(&code[3..5], 16).ok()?;
    Some([(letter << 6) | (d1 << 4) | d2, b])
}

/// Decodes the payload of a mode 03/07/0A answer (without the `43` byte).
/// On CAN the first byte is the number of codes; other protocols pad with `00 00`.
pub fn decode_dtc_response(payload: &[u8], can: bool) -> Vec<Dtc> {
    let pairs = |d: &[u8], max: usize| -> Vec<Dtc> {
        d.as_chunks::<2>()
            .0
            .iter()
            .take(max)
            .filter_map(|&[a, b]| decode_dtc(a, b))
            .collect()
    };
    let Some((&count, rest)) = payload.split_first() else {
        return Vec::new();
    };
    if can {
        // The count byte says how many codes follow: padding bytes some
        // clones add after them are not read as codes.
        return pairs(rest, count as usize);
    }
    if payload.len() % 2 == 1 {
        // Odd length: a count byte only when it matches what follows;
        // otherwise the answer was cut and the last half code is dropped
        // (shifting the pairs would invent codes the car never sent).
        if count as usize * 2 == rest.len() {
            return pairs(rest, usize::MAX);
        }
        return pairs(&payload[..payload.len() - 1], usize::MAX);
    }
    pairs(payload, usize::MAX)
}

/// Description shown to the user.
#[derive(Debug, Clone, Serialize, Deserialize)]
pub struct DtcInfo {
    pub code: String,
    /// Text in the requested language.
    pub description: String,
    /// System affected (powertrain, chassis, body, network...).
    pub system: String,
    /// `true` when the code is defined by SAE (same meaning on every car).
    pub generic: bool,
    /// `true` when the description came from a database, `false` when only
    /// the system could be inferred.
    pub known: bool,
    /// Brand whose table described the code (manufacturer-specific codes).
    pub brand: Option<String>,
    /// `false` when the text is in English because no translation exists yet.
    pub translated: bool,
}

/// One code of the generic table: English always, Brazilian Portuguese when
/// written. Unknown fields are refused, so a typo in the data file (`"pt-BR"`
/// instead of `"pt"`) fails the tests instead of silently losing the text.
#[derive(Debug, Deserialize)]
#[serde(deny_unknown_fields)]
struct Entry {
    en: String,
    pt: Option<String>,
}

type Db = HashMap<String, Entry>;
/// Brand → code → text (English, or Portuguese in `dtc_brands_pt.json`).
type BrandDb = HashMap<String, HashMap<String, String>>;

fn db() -> &'static Db {
    static DB: OnceLock<Db> = OnceLock::new();
    DB.get_or_init(|| {
        serde_json::from_str(include_str!("../data/dtc_descriptions.json"))
            .expect("valid DTC database")
    })
}

fn brand_db() -> &'static BrandDb {
    static DB: OnceLock<BrandDb> = OnceLock::new();
    DB.get_or_init(|| {
        serde_json::from_str(include_str!("../data/dtc_brands.json"))
            .expect("valid brand DTC database")
    })
}

fn brand_db_pt() -> &'static BrandDb {
    static DB: OnceLock<BrandDb> = OnceLock::new();
    DB.get_or_init(|| {
        serde_json::from_str(include_str!("../data/dtc_brands_pt.json"))
            .expect("valid Portuguese brand DTC database")
    })
}

/// Brands with a manufacturer-specific table.
pub const BRANDS: [&str; 11] = [
    "audi",
    "bmw",
    "chevrolet",
    "ford",
    "honda",
    "hyundai",
    "kia",
    "mazda",
    "nissan",
    "toyota",
    "volkswagen",
];

/// Maps a manufacturer name (e.g. from the VIN decoder, "Volkswagen (Brasil)")
/// to a brand table key. Motorcycles ("Honda Motos", "BMW Motorrad") get
/// none: the tables are for the brand's cars.
pub fn brand_from_manufacturer(manufacturer: &str) -> Option<&'static str> {
    let m = manufacturer.to_ascii_lowercase();
    if ["motos", "motorrad", "motorcycle"]
        .iter()
        .any(|w| m.contains(w))
    {
        return None;
    }
    BRANDS.iter().copied().find(|b| m.contains(b))
}

fn is_pt(lang: &str) -> bool {
    lang.to_ascii_lowercase().starts_with("pt")
}

/// Generic codes: second char 0 (and 2 for P, 3 for P3400-P3999 partially).
fn is_generic(code: &str) -> bool {
    let c = code.as_bytes();
    match (c.first(), c.get(1)) {
        (Some(b'P'), Some(b'0' | b'2')) => true,
        (Some(b'P'), Some(b'3')) => c.get(2).is_some_and(|&d| d >= b'4'),
        (Some(b'U'), Some(b'0' | b'3')) => true,
        // B3xxx and C3xxx are reserved for SAE (generic) codes too.
        (Some(b'B' | b'C'), Some(b'3')) => true,
        (Some(_), Some(b'0')) => true,
        _ => false,
    }
}

fn system_of(code: &str, pt: bool) -> String {
    let c: Vec<char> = code.chars().collect();
    let pick = |en: &str, ptx: &str| if pt { ptx.to_string() } else { en.to_string() };
    match c.first() {
        Some('P') => {
            let sub = match c.get(2) {
                Some('0') => pick(
                    "fuel/air metering and auxiliary emission controls",
                    "medição de ar/combustível e controles auxiliares de emissão",
                ),
                // P2Axx..P2Fxx are fuel/air metering, not hybrid (only P0A..P0F are).
                Some('1') | Some('2') => pick(
                    "fuel and air metering",
                    "medição de combustível e ar (injeção)",
                ),
                Some('3') => pick(
                    "ignition system or misfire",
                    "sistema de ignição ou falha de combustão",
                ),
                Some('4') => pick(
                    "auxiliary emission controls",
                    "controles auxiliares de emissão",
                ),
                Some('5') => pick(
                    "vehicle speed, idle control and auxiliary inputs",
                    "velocidade, controle de marcha lenta e entradas auxiliares",
                ),
                Some('6') => pick(
                    "computer and output circuits",
                    "módulo de controle (ECU) e circuitos de saída",
                ),
                Some('7') | Some('8') | Some('9') => pick("transmission", "transmissão (câmbio)"),
                Some('A'..='F') if c.get(1) == Some(&'0') => {
                    pick("hybrid propulsion", "propulsão híbrida")
                }
                Some('A') | Some('B') | Some('C') | Some('D') | Some('E') | Some('F')
                    if c.get(1) == Some(&'2') =>
                {
                    pick(
                        "fuel and air metering",
                        "medição de combustível e ar (injeção)",
                    )
                }
                _ => String::new(),
            };
            let main = pick("Powertrain", "Motor e transmissão");
            if sub.is_empty() {
                main
            } else {
                format!("{main}: {sub}")
            }
        }
        Some('C') => pick(
            "Chassis (brakes, ABS, suspension, steering)",
            "Chassi (freios, ABS, suspensão, direção)",
        ),
        Some('B') => pick(
            "Body (airbag, climate, lighting, comfort)",
            "Carroceria (airbag, climatização, iluminação, conforto)",
        ),
        Some('U') => pick(
            "Network / communication between modules",
            "Rede / comunicação entre módulos",
        ),
        _ => String::new(),
    }
}

/// Size of the trouble-code databases, shown on the Documentation screen.
#[derive(Debug, Clone, Serialize, PartialEq, Eq)]
#[serde(rename_all = "camelCase")]
pub struct DtcStats {
    /// Codes with a description in the main table.
    pub codes: usize,
    /// Of those, how many have a Brazilian Portuguese text.
    pub translated_pt: usize,
    /// Manufacturer tables: (brand, number of codes), in [`BRANDS`] order.
    pub brands: Vec<(String, usize)>,
}

/// Counts the entries of the bundled code databases.
pub fn stats() -> DtcStats {
    let main = db();
    DtcStats {
        codes: main.len(),
        translated_pt: main.values().filter(|e| e.pt.is_some()).count(),
        brands: BRANDS
            .iter()
            .map(|b| ((*b).to_string(), brand_db().get(*b).map_or(0, HashMap::len)))
            .collect(),
    }
}

/// Looks up a code. `lang` is `pt-BR`, `en-US`, etc.
pub fn describe(code: &str, lang: &str) -> DtcInfo {
    describe_for(code, lang, None)
}

/// Like [`describe`], also using the manufacturer table of `brand` (see
/// [`brand_from_manufacturer`]) for manufacturer-specific codes.
pub fn describe_for(code: &str, lang: &str, brand: Option<&str>) -> DtcInfo {
    let pt = is_pt(lang);
    let code_up = code.trim().to_ascii_uppercase();
    let generic = is_generic(&code_up);
    let system = system_of(&code_up, pt);
    let mut translated = true;
    let mut used_brand = None;
    let mut found: Option<String> = None;
    if !generic
        && let Some(b) = brand
        && let Some(text) = brand_db().get(b).and_then(|t| t.get(&code_up))
    {
        let pt_text = if pt {
            brand_db_pt().get(b).and_then(|t| t.get(&code_up))
        } else {
            None
        };
        found = Some(pt_text.unwrap_or(text).clone());
        used_brand = Some(b.to_string());
        translated = !pt || pt_text.is_some();
    }
    if found.is_none()
        && let Some(entry) = db().get(&code_up)
    {
        let wanted = if pt {
            entry.pt.as_ref()
        } else {
            Some(&entry.en)
        };
        found = Some(wanted.unwrap_or(&entry.en).clone());
        translated = wanted.is_some();
    }
    let (description, known) = match found {
        Some(text) => (text, true),
        None => {
            let text = match (pt, generic) {
                (true, true) => format!("Código genérico sem descrição na base. Sistema: {system}"),
                (true, false) => format!(
                    "Código próprio da montadora, sem descrição confiável na base. Sistema afetado: {system}."
                ),
                (false, true) => format!("Generic code not in the database. System: {system}"),
                (false, false) => format!(
                    "Carmaker's own code, no reliable description in the database. System affected: {system}."
                ),
            };
            (text, false)
        }
    };
    DtcInfo {
        code: code_up,
        description,
        system,
        generic,
        known,
        brand: used_brand,
        translated,
    }
}

#[cfg(test)]
mod tests {

    #[test]
    fn stats_count_the_databases() {
        let s = stats();
        assert!(s.codes > 9000, "{}", s.codes);
        assert!(s.translated_pt > 3000 && s.translated_pt <= s.codes);
        assert_eq!(s.brands.len(), BRANDS.len());
        assert!(s.brands.iter().all(|(_, n)| *n > 0));
    }

    use super::*;

    #[test]
    fn p2_codes_are_fuel_air_not_hybrid() {
        for c in ["P2A00", "P2B00", "P2C00"] {
            assert!(!describe(c, "pt-BR").system.contains("híbrida"), "{c}");
        }
        for code in ["P0A00", "P0D27", "P0E01", "P0F00"] {
            assert!(describe(code, "pt-BR").system.contains("híbrida"));
        }
        assert!(!describe("P2F00", "pt-BR").system.contains("híbrida"));
    }

    #[test]
    fn encode_rejects_signs_and_catalyst_texts_agree() {
        assert!(encode_dtc("P00+1").is_none());
        assert!(describe("P0421", "en-US").description.contains("Warm Up"));
    }

    #[test]
    fn brand_tables_have_portuguese_for_every_code() {
        for (brand, codes) in brand_db() {
            let pt = brand_db_pt().get(brand).expect(brand);
            for code in codes.keys() {
                let text = pt.get(code).unwrap_or_else(|| panic!("{brand} {code}"));
                assert!(!text.trim().is_empty(), "{brand} {code}");
            }
            assert_eq!(pt.len(), codes.len(), "{brand}");
        }
    }

    #[test]
    fn every_generic_code_has_portuguese() {
        assert!(db().iter().all(|(_, e)| e.pt.is_some()), "missing pt");
    }

    #[test]
    fn decodes_codes() {
        assert_eq!(decode_dtc(0x01, 0x33), Some(Dtc("P0133".into())));
        assert_eq!(decode_dtc(0x04, 0x20), Some(Dtc("P0420".into())));
        assert_eq!(decode_dtc(0xC1, 0x00), Some(Dtc("U0100".into())));
        assert_eq!(decode_dtc(0x41, 0x23), Some(Dtc("C0123".into())));
        assert_eq!(decode_dtc(0x9A, 0xBC), Some(Dtc("B1ABC".into())));
        assert_eq!(decode_dtc(0, 0), None);
    }

    #[test]
    fn encode_roundtrip() {
        for code in ["P0301", "P0420", "U0100", "C0035", "B1ABC", "P2196"] {
            let [a, b] = encode_dtc(code).unwrap();
            assert_eq!(decode_dtc(a, b).unwrap().0, code);
        }
    }

    #[test]
    fn response_can_and_legacy() {
        // CAN: count byte first.
        assert_eq!(
            decode_dtc_response(&[0x02, 0x01, 0x33, 0x04, 0x20], true),
            vec![Dtc("P0133".into()), Dtc("P0420".into())]
        );
        // ISO 9141 / KWP: padded with zeros.
        assert_eq!(
            decode_dtc_response(&[0x01, 0x33, 0x00, 0x00, 0x00, 0x00], false),
            vec![Dtc("P0133".into())]
        );
        assert!(decode_dtc_response(&[0x00], true).is_empty());
        let codes = |v: Vec<Dtc>| v.iter().map(|d| d.0.clone()).collect::<Vec<_>>();
        // Cut answer (not CAN): the last half code is dropped, pairs stay aligned.
        assert_eq!(
            codes(decode_dtc_response(&[0x01, 0x33, 0x02, 0x20, 0x03], false)),
            ["P0133", "P0220"]
        );
        // CAN: the count byte decides, padding after the codes is not read.
        assert_eq!(
            codes(decode_dtc_response(&[0x01, 0x01, 0x33, 0x02, 0x20], true)),
            ["P0133"]
        );
        assert!(decode_dtc_response(&[], true).is_empty());
    }

    #[test]
    fn descriptions() {
        let d = describe("p0301", "pt-BR");
        assert!(d.known && d.generic);
        assert!(d.description.contains("cilindro 1"));
        let d = describe("P0301", "en-US");
        assert!(d.description.contains("Cylinder 1"));
        let d = describe("P1234", "pt-BR");
        assert!(!d.known && !d.generic);
        assert!(d.description.contains("montadora"));
    }

    #[test]
    fn hybrid_ev_codes_are_translated() {
        // P0D27 (electric car charger) used to be English only.
        let d = describe("P0D27", "pt-BR");
        assert!(d.known && d.translated);
        assert!(!d.description.contains("Battery Charger"));
        assert!(
            describe("P0D27", "en-US")
                .description
                .contains("Battery Charger")
        );
        // P0001 got its Portuguese text from AndrOBD.
        assert!(describe("P0001", "pt-BR").translated);
    }

    #[test]
    fn codes_imported_from_obdex() {
        // Not in the older lists; title from OBDex (CC0), text written here.
        let d = describe("U02A6", "pt-BR");
        assert!(d.known && d.translated);
        assert!(d.description.contains("Perda de comunicação"));
        let d = describe("P029C", "pt-BR");
        assert!(d.known && d.translated);
        assert!(d.description.contains("bico injetor"));
        assert!(
            describe("P029C", "en-US")
                .description
                .contains("Injector Restricted")
        );
        // Every entry has English text; a Portuguese text, when present, is not empty.
        for (code, entry) in db() {
            assert!(!entry.en.is_empty(), "{code}");
            assert!(entry.pt.as_ref().is_none_or(|t| !t.is_empty()), "{code}");
        }
    }

    #[test]
    fn newer_body_codes_from_dtc_database() {
        let d = describe("B3A0F", "pt-BR");
        assert!(d.known && d.generic && d.translated);
        assert!(d.description.contains("condensador"));
        assert!(describe("B3A0F", "en-GB").description.contains("Condenser"));
    }

    /// Checks that keep the two languages telling the same story (see
    /// `tools/dtc_review.py`, which fixed the cases found in 2026-11).
    #[test]
    fn languages_agree_and_codes_are_well_formed() {
        let words = |t: &str| {
            let mut w: Vec<String> = t
                .split(|c: char| !c.is_ascii_alphanumeric())
                .filter(|w| !w.is_empty())
                .map(str::to_ascii_lowercase)
                .collect();
            w.sort();
            w
        };
        let reserved = |t: &str| t.to_lowercase().contains("reserv");
        let mut by_pt: HashMap<&str, (&str, &str)> = HashMap::new();
        for (code, e) in db() {
            // P0301, U0100...: letter, 0-3, three hex digits, upper case.
            let c = code.as_bytes();
            assert!(
                c.len() == 5
                    && b"PCBU".contains(&c[0])
                    && (b'0'..=b'3').contains(&c[1])
                    && c[2..]
                        .iter()
                        .all(|b| b.is_ascii_digit() || (b'A'..=b'F').contains(b)),
                "{code}"
            );
            assert_eq!(e.en.trim(), e.en, "{code}");
            let Some(pt) = e.pt.as_deref() else { continue };
            assert_eq!(pt.trim(), pt, "{code}");
            // "Reserved" in one language only means the two texts came from
            // different lists.
            assert_eq!(reserved(&e.en), reserved(pt), "{code}");
            // The same Portuguese for two codes whose English differs means
            // one of them is wrong (or loses the bank, sensor, letter...).
            if let Some((other, en)) = by_pt.insert(pt, (code, &e.en)) {
                assert_eq!(words(en), words(&e.en), "{other} and {code}: {pt}");
            }
        }
        for (brand, table) in brand_db() {
            assert!(BRANDS.contains(&brand.as_str()), "{brand}");
            for (code, text) in table {
                // Brand tables hold only the carmaker's own codes.
                assert!(!is_generic(code), "{brand} {code}");
                assert!(!text.trim().is_empty(), "{brand} {code}");
            }
        }
    }

    #[test]
    fn wrong_texts_fixed_in_the_review() {
        // Camshaft, not crankshaft.
        assert!(
            describe("P0365", "pt-BR")
                .description
                .contains("comando de válvulas")
        );
        // Pressure control solenoid, not shift solenoid.
        assert!(
            describe("P0775", "pt-BR")
                .description
                .contains("controle de pressão")
        );
        // Codes defined by SAE after the old list called them "reserved".
        assert!(
            describe("U0116", "en-US")
                .description
                .contains("Coolant Temperature")
        );
        // Bank and sensor in English too.
        assert!(
            describe("P0051", "en-US")
                .description
                .contains("Bank 2 Sensor 1")
        );
        // Body/chassis codes the sources disagree on show both meanings.
        let d = describe("B0106", "pt-BR");
        assert!(d.description.contains("varia conforme a montadora"));
        assert!(d.description.contains("airbag do passageiro"));
        // A copy of another code's text was removed: honest "no description".
        assert!(!describe("C0261", "pt-BR").known);
    }

    #[test]
    fn brand_specific_codes() {
        assert_eq!(
            brand_from_manufacturer("Volkswagen (Brasil)"),
            Some("volkswagen")
        );
        assert_eq!(brand_from_manufacturer("Honda (USA)"), Some("honda"));
        assert_eq!(brand_from_manufacturer("Fiat (Brasil)"), None);
        assert_eq!(brand_from_manufacturer("Honda Motos (Brasil)"), None);
        assert_eq!(brand_from_manufacturer("BMW Motorrad (Brasil)"), None);
        let d = describe_for("P1259", "en-US", Some("honda"));
        assert_eq!(d.brand.as_deref(), Some("honda"));
        assert!(d.description.contains("VTEC"));
        // Chevrolet table (GM list from DTC Database, MIT), picked by the
        // name the VIN decoder gives Brazilian Chevrolets.
        assert_eq!(
            brand_from_manufacturer("Chevrolet / GM (Brasil)"),
            Some("chevrolet")
        );
        let d = describe_for("P1345", "pt-BR", Some("chevrolet"));
        assert_eq!(d.brand.as_deref(), Some("chevrolet"));
        assert!(d.known && d.translated);
        assert!(!d.description.is_empty());
        assert!(
            describe_for("P1345", "en-US", Some("chevrolet"))
                .description
                .contains("CKP/CMP")
        );
        // A text that was already in a table is kept (Honda P1705).
        assert!(
            describe_for("P1705", "en-US", Some("honda"))
                .description
                .contains("Automatic Transaxle")
        );
        // Generic codes never use the brand table.
        assert!(
            describe_for("P0301", "en-US", Some("honda"))
                .brand
                .is_none()
        );
    }
}
