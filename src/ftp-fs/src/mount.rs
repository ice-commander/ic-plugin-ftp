use crate::ftp::{self, Failure, Session};
use ic_plugin_connection::{Entry, Reader, Server, Settings, Writer};
use std::sync::Arc;

pub struct Ftp(Arc<ftp::Mount>);

pub struct Transfer<D> {
    mount: Arc<ftp::Mount>,
    session: Session,
    data: D,
}

impl Ftp {
    fn at<T>(
        &self,
        path: &str,
        mut work: impl FnMut(&mut Session, &str) -> Result<T, Failure>,
    ) -> Result<T, String> {
        let path = self.0.config().resolve(path)?;
        self.0.with(|session| work(session, &path))
    }

    fn transfer<D>(
        &self,
        path: &str,
        mut start: impl FnMut(&mut Session, &str) -> Result<D, Failure>,
    ) -> Result<Transfer<D>, String> {
        let path = self.0.config().resolve(path)?;
        let (data, session) = self.0.on_session(|session| start(session, &path))?;
        Ok(Transfer {
            mount: self.0.clone(),
            session,
            data,
        })
    }
}

impl Server for Ftp {
    type Reader = Transfer<Box<dyn std::io::Read + Send>>;
    type Writer = Transfer<Box<dyn std::io::Write + Send>>;

    fn open(settings: &Settings) -> Option<Self> {
        Some(Self(Arc::new(ftp::Mount::new(ftp::Config {
            host: settings.text("host")?,
            port: settings.port("port", 21),
            user: settings
                .text("user")
                .unwrap_or_else(|| "anonymous".to_string()),
            pass: settings.text("pass").unwrap_or_default(),
            connect_timeout: settings.connect_timeout(),
            request_timeout: settings.request_timeout(),
        }))))
    }

    fn list(&mut self, path: &str) -> Result<Vec<Entry>, String> {
        self.at(path, Session::list)
    }

    fn read(&mut self, path: &str) -> Result<Vec<u8>, String> {
        self.at(path, Session::read)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), String> {
        self.at(path, |session, path| session.write(path, bytes))
    }

    fn create_dir(&mut self, path: &str) -> Result<(), String> {
        self.at(path, Session::create_dir)
    }

    fn remove(&mut self, path: &str) -> Result<(), String> {
        self.at(path, Session::remove)
    }

    fn rename(&mut self, from: &str, to: &str) -> Result<(), String> {
        let config = self.0.config();
        let (from, to) = (config.resolve(from)?, config.resolve(to)?);
        self.0.with(|session| session.rename(&from, &to))
    }

    fn open_read(&mut self, path: &str) -> Result<Self::Reader, String> {
        self.transfer(path, |session, path| {
            Ok(Box::new(session.start_read(path)?) as _)
        })
    }

    fn open_write(&mut self, path: &str, _size: u64) -> Result<Self::Writer, String> {
        self.transfer(path, |session, path| {
            Ok(Box::new(session.start_write(path)?) as _)
        })
    }
}

impl Reader for Transfer<Box<dyn std::io::Read + Send>> {
    fn read(&mut self, into: &mut [u8]) -> Result<usize, String> {
        self.data.read(into).map_err(|e| e.to_string())
    }

    fn finish(mut self) -> Result<(), String> {
        let end = self.session.finish_read(self.data);
        self.mount.settle(self.session, end)
    }
}

impl Writer for Transfer<Box<dyn std::io::Write + Send>> {
    fn write(&mut self, from: &[u8]) -> Result<usize, String> {
        self.data.write(from).map_err(|e| e.to_string())
    }

    fn finish(mut self) -> Result<(), String> {
        let end = self.session.finish_write(self.data);
        self.mount.settle(self.session, end)
    }
}
