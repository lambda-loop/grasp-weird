use std::fs::File;
use std::io::{self, BufWriter, Write};
use std::path::Path;
use std::process::{Child, Command, Stdio};

pub(super) struct RouteOutput {
    writer: Option<BufWriter<Box<dyn Write>>>,
    gzip: Option<Child>,
}

impl RouteOutput {
    pub(super) fn create(path: &Path) -> io::Result<Self> {
        let file = File::options().write(true).create_new(true).open(path)?;
        let mut gzip = None;
        let sink: Box<dyn Write> = if path.extension().is_some_and(|ext| ext == "gz") {
            let mut child = Command::new("gzip")
                .args(["-6", "-c"])
                .stdin(Stdio::piped())
                .stdout(file)
                .spawn()?;
            let sink = child.stdin.take().expect("stdin do gzip");
            gzip = Some(child);
            Box::new(sink)
        } else {
            Box::new(file)
        };
        let mut archive = Self {
            writer: Some(BufWriter::new(sink)),
            gzip,
        };
        writeln!(
            archive.writer(),
            "instance,method,seed,alpha,build_limit,score,cost,is_best,tour"
        )?;
        Ok(archive)
    }

    pub(super) fn writer(&mut self) -> &mut impl Write {
        self.writer.as_mut().expect("arquivo de rotas aberto")
    }

    pub(super) fn finish(mut self) -> io::Result<()> {
        self.writer().flush()?;
        drop(self.writer.take());
        if let Some(mut child) = self.gzip.take() {
            let status = child.wait()?;
            if !status.success() {
                return Err(io::Error::other(format!("gzip terminou com {status}.")));
            }
        }
        Ok(())
    }
}

impl Drop for RouteOutput {
    fn drop(&mut self) {
        drop(self.writer.take());
        if let Some(mut gzip) = self.gzip.take() {
            let _ = gzip.wait();
        }
    }
}
