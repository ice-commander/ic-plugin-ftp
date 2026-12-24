use ic_plugin_connection::Entry;
use std::net::{SocketAddr, TcpStream, ToSocketAddrs};
use std::sync::{Mutex, MutexGuard, PoisonError};
use std::time::Duration;
use suppaftp::types::FileType;
use suppaftp::{FtpError, FtpStream, Mode, Status};

#[derive(Clone)]
pub struct Config {
    pub host: String,
    pub port: u16,
    pub user: String,
    pub pass: String,
    pub connect_timeout: Option<Duration>,
    pub request_timeout: Option<Duration>,
}

pub struct Session {
    stream: FtpStream,
}

pub enum Failure {
    Refused(String),
    Broken(String),
}

impl From<FtpError> for Failure {
    fn from(error: FtpError) -> Self {
        match &error {
            FtpError::UnexpectedResponse(answer) if answer.status != Status::NotAvailable => {
                Self::Refused(error.to_string())
            }
            _ => Self::Broken(error.to_string()),
        }
    }
}

fn dial(address: &SocketAddr, limit: Option<Duration>) -> std::io::Result<TcpStream> {
    match limit {
        Some(limit) => TcpStream::connect_timeout(address, limit),
        None => TcpStream::connect(address),
    }
}

fn connect(cfg: &Config) -> Result<FtpStream, String> {
    let mut failure = format!("no address for {}", cfg.host);
    let addresses = (cfg.host.as_str(), cfg.port)
        .to_socket_addrs()
        .map_err(|e| e.to_string())?;
    for address in addresses {
        let tcp = match dial(&address, cfg.connect_timeout) {
            Ok(tcp) => tcp,
            Err(e) => {
                failure = e.to_string();
                continue;
            }
        };
        tcp.set_read_timeout(cfg.request_timeout)
            .map_err(|e| e.to_string())?;
        tcp.set_write_timeout(cfg.request_timeout)
            .map_err(|e| e.to_string())?;
        let (connect, request) = (cfg.connect_timeout, cfg.request_timeout);
        let mut stream = FtpStream::connect_with_stream(tcp)
            .map_err(|e| e.to_string())?
            .passive_stream_builder(move |address| {
                let data = dial(&address, connect).map_err(FtpError::ConnectionError)?;
                data.set_read_timeout(request)
                    .map_err(FtpError::ConnectionError)?;
                data.set_write_timeout(request)
                    .map_err(FtpError::ConnectionError)?;
                Ok(data)
            });
        if address.is_ipv6() {
            stream.set_mode(Mode::ExtendedPassive);
        } else {
            stream.set_passive_nat_workaround(true);
        }
        stream
            .login(&cfg.user, &cfg.pass)
            .map_err(|e| e.to_string())?;
        stream
            .transfer_type(FileType::Binary)
            .map_err(|e| e.to_string())?;
        return Ok(stream);
    }
    Err(failure)
}

impl Config {
    /// `remote_path` is never prepended: the host opens the panel there through `opens_at`.
    pub fn resolve(&self, path: &str) -> Result<String, String> {
        if path.contains(['\r', '\n']) {
            return Err(format!("FTP cannot carry a line break in a name: {path:?}"));
        }
        let path = if cfg!(windows) {
            path.replace('\\', "/")
        } else {
            path.to_string()
        };
        Ok(format!("/{}", path.trim_matches('/')))
    }
}

fn parted(path: &str) -> (&str, &str) {
    match path.rsplit_once('/') {
        Some((above, name)) if !above.is_empty() => (above, name),
        _ => ("/", path.trim_start_matches('/')),
    }
}

const BLANKS: [char; 2] = [' ', '\t'];
const MONTHS: [&str; 12] = [
    "jan", "feb", "mar", "apr", "may", "jun", "jul", "aug", "sep", "oct", "nov", "dec",
];

fn is_date(columns: &[&str]) -> bool {
    let [first, second, last] = columns else {
        return false;
    };
    let is_month = |text: &str| MONTHS.iter().any(|month| text.eq_ignore_ascii_case(month));
    let is_day = |text: &str| text.parse::<u8>().is_ok_and(|day| (1..=31).contains(&day));
    let is_time_or_year = last.contains(':') || (last.len() == 4 && last.parse::<u16>().is_ok());
    is_time_or_year && (is_month(first) && is_day(second) || is_day(first) && is_month(second))
}

fn after_columns(line: &str, count: usize) -> &str {
    (0..count).fold(line.trim_start_matches(BLANKS), |rest, _| {
        rest.find(BLANKS)
            .map_or("", |end| rest[end..].trim_start_matches(BLANKS))
    })
}

fn parsed(line: &str) -> Option<Entry> {
    let columns: Vec<&str> = line
        .split(BLANKS)
        .filter(|column| !column.is_empty())
        .collect();
    let kind = columns.first()?.chars().next()?;
    let (is_dir, size, name) = match kind {
        '0'..='9' => {
            let size = columns.get(2)?.replace([',', '.'], "");
            let name = after_columns(line, 3);
            (size == "<DIR>", size.parse().unwrap_or(0), name)
        }
        'd' | '-' | 'l' | 'b' | 'c' | 'p' | 's' => {
            let dated = columns.windows(3).skip(4).position(is_date);
            let date = dated.map_or(5, |at| at + 4);
            let name = after_columns(line, date + 3);
            match kind {
                '-' => (false, columns.get(date - 1)?.parse().unwrap_or(0), name),
                'l' => (false, 0, name.split(" -> ").next()?),
                _ => (kind == 'd', 0, name),
            }
        }
        _ => return None,
    };
    if matches!(name, "" | "." | "..") {
        return None;
    }
    Some(Entry {
        name: name.to_string(),
        is_dir,
        size,
        ..Entry::default()
    })
}

impl Session {
    fn alive(&mut self) -> bool {
        self.stream.pwd().is_ok()
    }

    pub fn list(&mut self, path: &str) -> Result<Vec<Entry>, Failure> {
        self.stream.cwd(path)?;
        let lines = self.stream.list(None)?;
        Ok(lines.iter().filter_map(|line| parsed(line)).collect())
    }

    pub fn read(&mut self, path: &str) -> Result<Vec<u8>, Failure> {
        use std::io::Read;
        let mut reader = self.stream.retr_as_stream(path)?;
        let mut body = Vec::new();
        let read = reader
            .read_to_end(&mut body)
            .map_err(FtpError::ConnectionError);
        let closed = self.stream.finalize_retr_stream(reader);
        read.and(closed)?;
        Ok(body)
    }

    pub fn write(&mut self, path: &str, bytes: &[u8]) -> Result<(), Failure> {
        let mut cursor = std::io::Cursor::new(bytes);
        self.stream.put_file(path, &mut cursor)?;
        Ok(())
    }

    pub fn start_read(&mut self, path: &str) -> Result<impl std::io::Read, Failure> {
        Ok(self.stream.retr_as_stream(path)?)
    }

    pub fn start_write(&mut self, path: &str) -> Result<impl std::io::Write, Failure> {
        Ok(self.stream.put_with_stream(path)?)
    }

    pub fn finish_read(&mut self, data: impl std::io::Read) -> Result<(), Failure> {
        Ok(self.stream.finalize_retr_stream(data)?)
    }

    pub fn finish_write(&mut self, data: impl std::io::Write) -> Result<(), Failure> {
        Ok(self.stream.finalize_put_stream(data)?)
    }

    pub fn create_dir(&mut self, path: &str) -> Result<(), Failure> {
        Ok(self.stream.mkdir(path)?)
    }

    pub fn remove(&mut self, path: &str) -> Result<(), Failure> {
        let refused = match self.stream.rm(path).map_err(Failure::from) {
            Err(Failure::Refused(reason)) => reason,
            outcome => return outcome,
        };
        if self.stream.rmdir(path).is_ok() {
            return Ok(());
        }
        if self.is_folder_and_not_a_link(path)? {
            self.remove_folder(path)
        } else {
            Err(Failure::Refused(refused))
        }
    }

    fn is_folder_and_not_a_link(&mut self, path: &str) -> Result<bool, Failure> {
        let (above, name) = parted(path);
        let beside = self.list(above)?;
        Ok(beside
            .iter()
            .any(|entry| entry.is_dir && entry.name == name))
    }

    fn remove_folder(&mut self, path: &str) -> Result<(), Failure> {
        for entry in self.list(path)? {
            let inner = format!("{path}/{}", entry.name);
            if entry.is_dir {
                self.remove_folder(&inner)?;
            } else {
                self.stream.rm(&inner).map_err(|e| match e.into() {
                    Failure::Refused(reason) => Failure::Refused(format!("{inner}: {reason}")),
                    broken => broken,
                })?;
            }
        }
        self.stream.cwd(parted(path).0)?;
        Ok(self.stream.rmdir(path)?)
    }

    pub fn rename(&mut self, from: &str, to: &str) -> Result<(), Failure> {
        Ok(self.stream.rename(from, to)?)
    }
}

pub struct Mount {
    cfg: Config,
    idle: Mutex<Vec<Session>>,
}

impl Mount {
    pub fn new(cfg: Config) -> Self {
        Self {
            cfg,
            idle: Mutex::new(Vec::new()),
        }
    }

    pub fn config(&self) -> &Config {
        &self.cfg
    }

    fn idle(&self) -> MutexGuard<'_, Vec<Session>> {
        self.idle.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn give_back(&self, session: Session) {
        self.idle().push(session);
    }

    pub fn settle(&self, session: Session, end: Result<(), Failure>) -> Result<(), String> {
        let outcome = match end {
            Err(Failure::Broken(reason)) => return Err(reason),
            Err(Failure::Refused(reason)) => Err(reason),
            Ok(()) => Ok(()),
        };
        self.give_back(session);
        outcome
    }

    fn session(&self) -> Result<Session, String> {
        let waiting = self.idle().pop();
        if let Some(mut session) = waiting {
            if session.alive() {
                return Ok(session);
            }
            self.idle().clear();
        }
        Ok(Session {
            stream: connect(&self.cfg)?,
        })
    }

    // One retry: most servers drop an idle control connection and the next call fails.
    pub fn on_session<T>(
        &self,
        mut work: impl FnMut(&mut Session) -> Result<T, Failure>,
    ) -> Result<(T, Session), String> {
        for attempt in 0..2 {
            let mut session = self.session()?;
            match work(&mut session) {
                Ok(value) => return Ok((value, session)),
                Err(Failure::Refused(reason)) => {
                    self.give_back(session);
                    return Err(reason);
                }
                Err(Failure::Broken(reason)) if attempt == 1 => return Err(reason),
                Err(Failure::Broken(_)) => {}
            }
        }
        Err("the server kept refusing".to_string())
    }

    pub fn with<T>(
        &self,
        work: impl FnMut(&mut Session) -> Result<T, Failure>,
    ) -> Result<T, String> {
        let (value, session) = self.on_session(work)?;
        self.give_back(session);
        Ok(value)
    }
}
