use std::fs::{self, File};
use std::io::{self, BufRead, BufReader};
use std::path::{Path, PathBuf};

pub use crate::problem::InstanceData;
use crate::problem::{Problem, classical_lib, op_lib};

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum InstanceFormat {
    Classical,
    OpLib,
}

impl InstanceFormat {
    pub fn directory(self) -> &'static str {
        match self {
            Self::Classical => "data",
            Self::OpLib => "OPLib",
        }
    }

    fn extension(self) -> &'static str {
        match self {
            Self::Classical => "txt",
            Self::OpLib => "oplib",
        }
    }
}

#[derive(Debug, Clone)]
pub struct Instance {
    pub name: String,
    pub format: InstanceFormat,
    path: PathBuf,
}

impl Instance {
    /// Localiza um arquivo pelo nome em `data/` ou `OPLib/`, a partir da raiz dada.
    pub fn from_name(root: &Path, name: &str) -> io::Result<Self> {
        let filename = Path::new(name);
        if filename.file_name() != Some(filename.as_os_str()) {
            return Err(io::Error::new(
                io::ErrorKind::InvalidInput,
                format!("Informe um nome de arquivo sem diretório ({name:?})"),
            ));
        }
        let mut instance = Self::from_path(filename)?;
        instance.path = root.join(instance.format.directory()).join(filename);
        Ok(instance)
    }

    /// Aceita uma instância de qualquer diretório, identificada pela extensão.
    pub fn from_path(path: impl Into<PathBuf>) -> io::Result<Self> {
        let path = path.into();
        let extension = path.extension().and_then(|ext| ext.to_str());
        let format = [InstanceFormat::Classical, InstanceFormat::OpLib]
            .into_iter()
            .find(|format| extension == Some(format.extension()))
            .ok_or_else(|| {
                io::Error::new(
                    io::ErrorKind::InvalidInput,
                    format!("Esperava um arquivo .txt ou .oplib ({})", path.display()),
                )
            })?;
        let name = path.file_name().unwrap().to_string_lossy().into_owned();
        Ok(Self { name, format, path })
    }

    pub fn list(root: &Path, format: InstanceFormat) -> io::Result<Vec<Self>> {
        let directory = root.join(format.directory());
        let mut instances = Vec::new();
        let entries = fs::read_dir(&directory).map_err(|err| {
            io::Error::new(err.kind(), format!("{} ({err})", directory.display()))
        })?;
        for entry in entries {
            let entry = entry?;
            let path = entry.path();
            if entry.file_type()?.is_file()
                && path.extension().and_then(|ext| ext.to_str()) == Some(format.extension())
            {
                instances.push(Self {
                    name: entry.file_name().to_string_lossy().into_owned(),
                    format,
                    path,
                });
            }
        }
        instances.sort_unstable_by(|left, right| left.name.cmp(&right.name));
        Ok(instances)
    }

    pub fn path(&self) -> &Path {
        &self.path
    }

    /// Lê apenas o limite de custo no cabeçalho.
    pub fn cost_limit(&self) -> io::Result<f64> {
        let mut lines = BufReader::new(File::open(&self.path)?).lines();
        let limit = match self.format {
            InstanceFormat::Classical => lines
                .next()
                .transpose()?
                .and_then(|header| classical_lib::cost_limit(&header)),
            InstanceFormat::OpLib => {
                let mut limit = None;
                for line in lines {
                    let line = line?;
                    if !op_lib::is_header_line(&line) {
                        break;
                    }
                    if let Some(value) = op_lib::header_value(&line, "COST_LIMIT") {
                        limit = value.parse().ok();
                        break;
                    }
                }
                limit
            }
        };
        limit
            .filter(|limit| limit.is_finite() && *limit >= 0.0)
            .ok_or_else(|| io::Error::new(io::ErrorKind::InvalidData, "Limite de custo inválido"))
    }

    pub fn load(&self) -> io::Result<InstanceData> {
        let parse = match self.format {
            InstanceFormat::Classical => Problem::parse_classical,
            InstanceFormat::OpLib => Problem::parse_oplib,
        };
        fs::read_to_string(&self.path)
            .and_then(|input| parse(&input))
            .map_err(|err| io::Error::new(err.kind(), format!("{} ({err})", self.path.display())))
    }
}
