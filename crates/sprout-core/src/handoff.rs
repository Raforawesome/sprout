//! Passes links on to the Sprout that's already open.
//!
//! macOS does this by itself. Elsewhere, every link starts Sprout again.

use crate::{DataDir, Result, error::IoContext};
use std::{
    fs::{self, File},
    io::{self, BufRead, BufReader, Read, Write},
    net::{Ipv4Addr, SocketAddr, TcpListener, TcpStream},
    path::Path,
    thread,
    time::{Duration, Instant},
};

/// Longer than any link from Nexus Mods.
const MAX_MESSAGE: u64 = 8 * 1024;
const ACCEPTED: &str = "ok\n";

/// What a new Sprout should do.
#[derive(Debug, PartialEq, Eq)]
pub enum Startup {
    Open,
    /// An open Sprout has the links now, so there's nothing left to do.
    Exit,
}

/// Gives the links to a Sprout that's already open. If there's none, `receive`
/// gets these links, and those of every Sprout that's started later.
pub fn hand_off(
    data: &DataDir,
    links: Vec<String>,
    receive: impl Fn(String) + Send + 'static,
) -> Result<Startup> {
    hand_off_within(data, links, receive, Duration::from_secs(5))
}

fn hand_off_within(
    data: &DataDir,
    mut links: Vec<String>,
    receive: impl Fn(String) + Send + 'static,
    patience: Duration,
) -> Result<Startup> {
    let (lock_path, address_path) = (data.lock_file(), data.address_file());
    let lock = File::create(&lock_path).context("open", &lock_path)?;
    let start = Instant::now();
    loop {
        // The system releases this however the other Sprout ends.
        if lock.try_lock().is_ok() {
            links.into_iter().for_each(&receive);
            listen(&address_path, lock, receive).context("write to", &address_path)?;
            return Ok(Startup::Open);
        }
        if links.is_empty() {
            return Ok(Startup::Open);
        }
        // The other one may still be starting, or just closing.
        links.retain(|link| send(&address_path, link).is_err());
        if links.is_empty() {
            return Ok(Startup::Exit);
        }
        if start.elapsed() > patience {
            links.into_iter().for_each(receive);
            return Ok(Startup::Open);
        }
        thread::sleep(Duration::from_millis(50));
    }
}

fn listen(
    address_path: &Path,
    lock: File,
    receive: impl Fn(String) + Send + 'static,
) -> io::Result<()> {
    let listener = TcpListener::bind((Ipv4Addr::LOCALHOST, 0))?;
    // Web pages and other users can connect too, but can't read this.
    let mut secret = [0; 16];
    getrandom::fill(&mut secret)?;
    let secret: String = secret.iter().map(|byte| format!("{byte:02x}")).collect();

    // Only the user can read temporary files.
    let folder = address_path.parent().unwrap_or(Path::new("."));
    let mut file = tempfile::NamedTempFile::new_in(folder)?;
    write!(file, "{}\n{secret}\n", listener.local_addr()?)?;
    file.persist(address_path)?;

    thread::spawn(move || {
        let _lock = lock;
        for stream in listener.incoming().flatten() {
            // Whoever sent something else gets no answer.
            if let Ok(Some(link)) = read_link(&stream, &secret) {
                receive(link);
                let _ = (&stream).write_all(ACCEPTED.as_bytes());
            }
        }
    });
    Ok(())
}

fn read_link(stream: &TcpStream, secret: &str) -> io::Result<Option<String>> {
    stream.set_read_timeout(Some(Duration::from_secs(1)))?;
    let mut lines = BufReader::new(stream.take(MAX_MESSAGE)).lines();
    if lines.next().transpose()?.as_deref() != Some(secret) {
        return Ok(None);
    }
    lines.next().transpose()
}

fn send(address_path: &Path, link: &str) -> io::Result<()> {
    let invalid = || io::Error::from(io::ErrorKind::InvalidData);
    let saved = fs::read_to_string(address_path)?;
    let (address, secret) = saved.trim_end().split_once('\n').ok_or_else(invalid)?;
    let address: SocketAddr = address.parse().map_err(|_| invalid())?;
    if link.contains(['\r', '\n']) {
        return Err(invalid());
    }

    let mut stream = TcpStream::connect_timeout(&address, Duration::from_secs(1))?;
    stream.set_read_timeout(Some(Duration::from_secs(3)))?;
    stream.write_all(format!("{secret}\n{link}\n").as_bytes())?;
    // Another program may have this port by now.
    let mut answer = String::new();
    stream
        .take(ACCEPTED.len() as u64)
        .read_to_string(&mut answer)?;
    (answer == ACCEPTED).then_some(()).ok_or_else(invalid)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::mpsc::{self, Receiver};

    fn start(data: &DataDir, links: &[&str]) -> (Startup, Receiver<String>) {
        let (sender, receiver) = mpsc::channel();
        let links = links.iter().map(|link| link.to_string()).collect();
        let receive = move |link| sender.send(link).unwrap();
        let patience = Duration::from_millis(200);
        let startup = hand_off_within(data, links, receive, patience).unwrap();
        (startup, receiver)
    }

    fn next(receiver: &Receiver<String>) -> Option<String> {
        receiver.recv_timeout(Duration::from_millis(500)).ok()
    }

    fn data() -> (tempfile::TempDir, DataDir) {
        let tmp = tempfile::tempdir().unwrap();
        let data = DataDir::open(tmp.path()).unwrap();
        (tmp, data)
    }

    #[test]
    fn the_first_sprout_gets_every_link() {
        let (_tmp, data) = data();
        let (startup, first) = start(&data, &["nxm://1"]);
        assert_eq!(startup, Startup::Open);
        assert_eq!(next(&first).as_deref(), Some("nxm://1"));

        for link in ["nxm://2", "nxm://3"] {
            assert_eq!(start(&data, &[link]).0, Startup::Exit);
            assert_eq!(next(&first).as_deref(), Some(link));
        }
        // Without a link, it's the user who wants another window.
        assert_eq!(start(&data, &[]).0, Startup::Open);
    }

    #[test]
    fn keeps_the_link_if_the_other_sprout_does_not_answer() {
        let (_tmp, data) = data();
        let lock = File::create(data.lock_file()).unwrap();
        lock.try_lock().unwrap();
        fs::write(data.address_file(), "127.0.0.1:1\nold\n").unwrap();
        let (startup, own) = start(&data, &["nxm://1"]);
        assert_eq!(startup, Startup::Open);
        assert_eq!(next(&own).as_deref(), Some("nxm://1"));
    }

    #[test]
    fn ignores_whoever_does_not_know_the_secret() {
        let (_tmp, data) = data();
        let (_, first) = start(&data, &[]);
        let saved = fs::read_to_string(data.address_file()).unwrap();
        let (address, _) = saved.split_once('\n').unwrap();
        let mut stream = TcpStream::connect(address).unwrap();
        stream.write_all(b"POST / HTTP/1.1\nnxm://1\n").unwrap();
        assert_eq!(next(&first), None);
        assert_eq!(start(&data, &["nxm://2"]).0, Startup::Exit);
        assert_eq!(next(&first).as_deref(), Some("nxm://2"));
    }
}
