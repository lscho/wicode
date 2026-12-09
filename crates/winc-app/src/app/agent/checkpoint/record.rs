use super::*;

impl Version {
    fn json(&self) -> Json {
        Json::object([
            (
                "kind",
                Json::String(
                    match self.kind {
                        Kind::File => "file",
                        Kind::Link => "link",
                        Kind::DirectoryLink => "dir-link",
                    }
                    .into(),
                ),
            ),
            ("hash", Json::String(self.hash.clone())),
            ("len", Json::String(self.len.to_string())),
            ("mode", Json::Number(self.mode.into())),
        ])
    }

    fn parse(j: &Json) -> Option<Self> {
        let kind = match j.get("kind")?.as_str()? {
            "file" => Kind::File,
            "link" => Kind::Link,
            "dir-link" if cfg!(windows) => Kind::DirectoryLink,
            _ => return None,
        };
        let hash = j.get("hash")?.as_str()?;
        if hash.len() != 64
            || !hash
                .bytes()
                .all(|c| c.is_ascii_digit() || (b'a'..=b'f').contains(&c))
        {
            return None;
        }
        let len = j.get("len")?.as_str()?.parse().ok()?;
        let mode = j.get("mode")?.as_number()?;
        let max = if kind != Kind::File {
            0
        } else if cfg!(unix) {
            0o777
        } else {
            1
        };
        if !(0.0..=f64::from(max)).contains(&mode)
            || mode.fract() != 0.0
            || kind != Kind::File && len > 65536
        {
            return None;
        }
        Some(Self {
            kind,
            hash: hash.to_owned(),
            len,
            mode: mode as u32,
        })
    }

    fn description(&self) -> String {
        let kind = match self.kind {
            Kind::File => t!("agent-checkpoint-file"),
            _ => t!("agent-checkpoint-link"),
        };
        let mode = if self.kind == Kind::File && cfg!(unix) {
            format!(" · {:04o}", self.mode)
        } else {
            String::new()
        };
        format!("{kind} · {} B{mode} · {}", self.len, &self.hash[..12])
    }
}

impl DiskChange {
    pub(in crate::app::agent) fn json(&self) -> Json {
        use std::fmt::Write;
        let mut path = String::new();
        for byte in path_bytes(&self.path) {
            let _ = write!(path, "{byte:02x}");
        }
        Json::object([
            ("path", Json::String(path)),
            ("windows", Json::Bool(cfg!(windows))),
            (
                "before",
                self.before.as_ref().map_or(Json::Null, Version::json),
            ),
            (
                "after",
                self.after.as_ref().map_or(Json::Null, Version::json),
            ),
            ("observed", Json::Bool(self.observed)),
        ])
    }

    pub(in crate::app::agent) fn parse(j: &Json) -> Option<Self> {
        if j.get("windows")?.as_bool()? != cfg!(windows) {
            return None;
        }
        let hex = j.get("path")?.as_str()?;
        if !hex.is_ascii() || !hex.len().is_multiple_of(2) {
            return None;
        }
        let bytes = (0..hex.len())
            .step_by(2)
            .map(|i| u8::from_str_radix(&hex[i..i + 2], 16).ok())
            .collect::<Option<Vec<_>>>()?;
        let path = bytes_path(&bytes)?;
        if !safe_relative(&path) || path.as_os_str().as_encoded_bytes().contains(&0) {
            return None;
        }
        let version = |key| match j.get(key)? {
            Json::Null => Some(None),
            v => Some(Some(Version::parse(v)?)),
        };
        let change = Self {
            path,
            before: version("before")?,
            after: version("after")?,
            observed: j.get("observed")?.as_bool()?,
        };
        (change.before.is_some() || change.after.is_some()).then_some(change)
    }

    pub(in crate::app::agent) fn into_change(self) -> Change {
        Change {
            path: self.path.display().to_string(),
            before: None,
            after: String::new(),
            turn: None,
            disk: Some(self),
        }
    }

    pub(in crate::app::agent) fn description(&self) -> String {
        let describe = |version: Option<&Version>| {
            version.map_or_else(
                || t!("agent-checkpoint-absent").to_owned(),
                Version::description,
            )
        };
        format!(
            "{} → {}",
            describe(self.before.as_ref()),
            describe(self.after.as_ref())
        )
    }

    pub(in crate::app::agent) fn preview(
        &self,
        store: &Store,
    ) -> io::Result<(Option<String>, String)> {
        let side = |v: &Version| -> io::Result<String> {
            if let Some(text) = store.text(v)? {
                return Ok(
                    if text.is_empty()
                        || self
                            .before
                            .as_ref()
                            .zip(self.after.as_ref())
                            .is_some_and(|(a, b)| a.mode != b.mode || a.kind != b.kind)
                    {
                        format!("{}\n\n{text}", v.description())
                    } else {
                        text
                    },
                );
            }
            if v.kind != Kind::File {
                let mut bytes = Vec::new();
                store.verified(v, &mut bytes)?;
                let path = bytes_path(&bytes).ok_or_else(|| other("Invalid link target"))?;
                return Ok(format!("{}\n{}", v.description(), path.display()));
            }
            Ok(v.description())
        };
        Ok((
            self.before.as_ref().map(side).transpose()?,
            self.after
                .as_ref()
                .map(side)
                .transpose()?
                .unwrap_or_default(),
        ))
    }
}

impl Store {
    pub(in crate::app::agent) fn text(&self, version: &Version) -> io::Result<Option<String>> {
        if version.kind != Kind::File || version.len > files::MAX_TEXT as u64 {
            return Ok(None);
        }
        let mut bytes = Vec::new();
        self.verified(version, &mut bytes)?;
        Ok(files::decode(&bytes).ok().map(|(s, _)| s))
    }
}
