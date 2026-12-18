use cg_core::Cell;
use serde::{Deserialize, Serialize};
use std::fs;
use std::io::{self, Write};
use std::path::PathBuf;

#[derive(Clone, Copy, Debug, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AnnotationKind {
    Npc,
    Gathering,
    LevelOneMonster,
    SpecialEvent,
}

impl AnnotationKind {
    pub const ALL: [Self; 4] = [
        Self::Npc,
        Self::Gathering,
        Self::LevelOneMonster,
        Self::SpecialEvent,
    ];
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct MapAnnotation {
    pub id: String,
    pub map_key: String,
    pub kind: AnnotationKind,
    pub cell: Cell,
    pub name: String,
    #[serde(default)]
    pub note: String,
    #[serde(default)]
    pub created_at: i64,
    #[serde(default)]
    pub updated_at: i64,
}

#[derive(Clone, Debug)]
pub struct AnnotationStore {
    path: PathBuf,
    annotations: Vec<MapAnnotation>,
}

#[derive(Default, Serialize, Deserialize)]
struct AnnotationFile {
    schema_version: u32,
    annotations: Vec<MapAnnotation>,
}

impl AnnotationStore {
    pub fn load(path: impl Into<PathBuf>) -> Self {
        let path = path.into();
        let file = fs::read_to_string(&path)
            .ok()
            .and_then(|text| serde_json::from_str::<AnnotationFile>(&text).ok())
            .filter(|file| file.schema_version == 1)
            .unwrap_or_default();
        Self {
            path,
            annotations: file.annotations,
        }
    }

    pub fn empty(path: impl Into<PathBuf>) -> Self {
        Self {
            path: path.into(),
            annotations: Vec::new(),
        }
    }

    pub fn all(&self) -> &[MapAnnotation] {
        &self.annotations
    }

    pub fn get(&self, id: &str) -> Option<&MapAnnotation> {
        self.annotations
            .iter()
            .find(|annotation| annotation.id == id)
    }

    pub fn for_map(&self, map_key: &str) -> Vec<&MapAnnotation> {
        let key = normalize_map_key(map_key);
        self.annotations
            .iter()
            .filter(|annotation| normalize_map_key(&annotation.map_key) == key)
            .collect()
    }

    pub fn add(&mut self, annotation: MapAnnotation) -> Result<(), &'static str> {
        if annotation.id.trim().is_empty()
            || annotation.map_key.trim().is_empty()
            || annotation.name.trim().is_empty()
            || self.annotations.iter().any(|item| item.id == annotation.id)
        {
            return Err("invalid or duplicate annotation");
        }
        self.annotations.push(annotation);
        Ok(())
    }

    pub fn update(
        &mut self,
        id: &str,
        kind: AnnotationKind,
        name: String,
        note: String,
        updated_at: i64,
    ) -> Result<(), &'static str> {
        if name.trim().is_empty() {
            return Err("annotation name is empty");
        }
        let annotation = self
            .annotations
            .iter_mut()
            .find(|annotation| annotation.id == id)
            .ok_or("annotation not found")?;
        annotation.kind = kind;
        annotation.name = name.trim().to_owned();
        annotation.note = note.trim().to_owned();
        annotation.updated_at = updated_at;
        Ok(())
    }

    pub fn delete(&mut self, id: &str) -> Result<(), &'static str> {
        let len_before = self.annotations.len();
        self.annotations.retain(|annotation| annotation.id != id);
        (self.annotations.len() != len_before)
            .then_some(())
            .ok_or("annotation not found")
    }

    pub fn save(&self) -> io::Result<()> {
        if let Some(parent) = self.path.parent() {
            fs::create_dir_all(parent)?;
        }
        let file = AnnotationFile {
            schema_version: 1,
            annotations: self.annotations.clone(),
        };
        let text = serde_json::to_string_pretty(&file)
            .map_err(|error| io::Error::new(io::ErrorKind::InvalidData, error))?;
        let temp = self.path.with_extension("json.tmp");
        let mut output = fs::File::create(&temp)?;
        output.write_all(text.as_bytes())?;
        output.sync_all()?;
        drop(output);
        fs::rename(temp, &self.path)
    }
}

fn normalize_map_key(map_key: &str) -> String {
    map_key
        .trim()
        .replace('/', "\\")
        .trim_start_matches(".\\")
        .to_ascii_lowercase()
}

#[cfg(test)]
impl MapAnnotation {
    pub fn sample(id: &str, map_key: &str) -> Self {
        Self {
            id: id.into(),
            map_key: map_key.into(),
            kind: AnnotationKind::SpecialEvent,
            cell: Cell::new(3, 4),
            name: "事件".into(),
            note: String::new(),
            created_at: 1,
            updated_at: 1,
        }
    }
}
