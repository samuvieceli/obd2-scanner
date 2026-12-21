//! Recording export to CSV (international or Excel pt-BR).

use super::*;

impl Session {
    /// Columns present in the frames, in catalog order.
    pub(super) fn columns(&self) -> Vec<(String, String)> {
        let present = self.reading_keys();
        let mut seen = std::collections::HashSet::new();
        let mut cols: Vec<(String, String)> = self
            .pids
            .iter()
            .filter(|p| present.contains(&p.key.as_str()) && seen.insert(&p.key))
            .map(|p| (p.key.clone(), p.unit.clone()))
            .collect();
        for k in present {
            if !cols.iter().any(|(c, _)| c == k) {
                cols.push((k.to_string(), String::new()));
            }
        }
        cols
    }

    /// Streams wide CSV (`O(1)` column index lookup via `col_map`) into `out`.
    pub fn write_csv(
        &self,
        style: CsvStyle,
        bom: bool,
        out: &mut impl std::io::Write,
    ) -> std::io::Result<()> {
        self.write_csv_filtered(style, bom, |_, unit| Some(unit.to_owned()), out)
    }

    /// Streams wide CSV (`O(1)` column index lookup via `col_map`) into `out`,
    /// keeping only columns for which `filter_col(key, unit)` returns
    /// `Some(sanitized_unit)`.
    pub fn write_csv_filtered(
        &self,
        style: CsvStyle,
        bom: bool,
        mut filter_col: impl FnMut(&str, &str) -> Option<String>,
        out: &mut impl std::io::Write,
    ) -> std::io::Result<()> {
        let (sep, dec) = match style {
            CsvStyle::Standard => (b',', '.'),
            CsvStyle::ExcelBr => (b';', ','),
        };
        fn write_num(
            out: &mut impl std::io::Write,
            num_buf: &mut String,
            dec: char,
            v: f64,
        ) -> std::io::Result<()> {
            num_buf.clear();
            let _ = write!(num_buf, "{v}");
            if dec == ','
                && let Some(p) = num_buf.find('.')
            {
                num_buf.replace_range(p..p + 1, ",");
            }
            out.write_all(num_buf.as_bytes())
        }
        fn write_csv_field(
            out: &mut impl std::io::Write,
            sep: u8,
            field: &str,
        ) -> std::io::Result<()> {
            let needs_quote = field
                .bytes()
                .any(|b| b == sep || b == b'"' || b == b'\r' || b == b'\n');
            if !needs_quote {
                return out.write_all(field.as_bytes());
            }
            out.write_all(b"\"")?;
            for (i, part) in field.split('"').enumerate() {
                if i > 0 {
                    out.write_all(b"\"\"")?;
                }
                out.write_all(part.as_bytes())?;
            }
            out.write_all(b"\"")
        }
        let mut num_buf = String::with_capacity(32);
        let cols: Vec<(String, String)> = self
            .columns()
            .into_iter()
            .filter_map(|(key, unit)| {
                let clean_unit = filter_col(&key, &unit)?;
                Some((key, clean_unit))
            })
            .collect();
        let col_index: HashMap<&str, usize> = cols
            .iter()
            .enumerate()
            .map(|(i, (k, _))| (k.as_str(), i))
            .collect();
        let mut marked = vec![
            0usize;
            if self.marks.is_empty() {
                0
            } else {
                self.frames.len()
            }
        ];
        for m in &self.marks {
            let i = self.frames.partition_point(|f| f.t_ms < *m);
            if let Some(n) = marked.get_mut(i.min(self.frames.len().saturating_sub(1))) {
                *n += 1;
            }
        }
        if bom {
            out.write_all("\u{FEFF}".as_bytes())?;
        }
        out.write_all(b"time_s")?;
        for (key, unit) in &cols {
            out.write_all(&[sep])?;
            let safe;
            let key = if key.trim_start().starts_with(['=', '+', '-', '@']) {
                safe = format!("'{key}");
                &safe
            } else {
                key
            };
            if unit.is_empty() {
                write_csv_field(out, sep, key)?;
            } else {
                let header = format!("{key} ({unit})");
                write_csv_field(out, sep, &header)?;
            }
        }
        if !self.marks.is_empty() {
            out.write_all(&[sep])?;
            out.write_all(b"mark")?;
        }
        out.write_all(b"\r\n")?;
        let mut row: Vec<Option<f64>> = vec![None; cols.len()];
        for (i, f) in self.frames.iter().enumerate() {
            write_num(out, &mut num_buf, dec, f.t_ms as f64 / 1000.0)?;
            for (k, &v) in f.values.iter() {
                if let Some(&idx) = col_index.get(k) {
                    row[idx] = Some(v);
                }
            }
            for cell in &mut row {
                out.write_all(&[sep])?;
                if let Some(v) = cell.take() {
                    write_num(out, &mut num_buf, dec, v)?;
                }
            }
            if !self.marks.is_empty() {
                out.write_all(&[sep])?;
                if marked[i] > 0 {
                    write!(out, "{}", marked[i])?;
                }
            }
            out.write_all(b"\r\n")?;
        }
        Ok(())
    }

    /// Wide CSV: one row per cycle, one column per parameter. Empty cell = not read.
    pub fn to_csv(&self, style: CsvStyle) -> String {
        let mut buf = Vec::with_capacity(self.frames.len() * (self.pids.len().min(16) + 1) * 8);
        self.write_csv(style, false, &mut buf)
            .expect("writing CSV to memory never fails");
        String::from_utf8(buf).expect("CSV is valid UTF-8")
    }
}
