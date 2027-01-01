//! One window per user folder: a second start shows the first one and leaves.
#[cfg(unix)]
use std::io::{Read, Write};
#[cfg(unix)]
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::Path;

use futures::channel::mpsc::{unbounded, UnboundedReceiver};

/// `None` when the app already runs for `user_data` and was asked to come forward; otherwise the requests of later
/// starts.
pub fn claim(user_data: &Path) -> Option<UnboundedReceiver<()>> {
    let (send, later) = unbounded();
    #[cfg(unix)]
    {
        let socket = user_data.join("instance.sock");
        if let Ok(mut running) = UnixStream::connect(&socket) {
            if running.write_all(b"show").is_ok() {
                return None;
            }
        }
        // left behind by an app that did not end properly
        let _ = std::fs::remove_file(&socket);
        match UnixListener::bind(&socket) {
            Ok(listener) => {
                std::thread::spawn(move || {
                    for stream in listener.incoming().flatten() {
                        let mut word = [0; 4];
                        let mut stream = stream;
                        let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(1)));
                        if stream.read_exact(&mut word).is_ok()
                            && &word == b"show"
                            && send.unbounded_send(()).is_err()
                        {
                            break;
                        }
                    }
                });
            }
            Err(e) => eprintln!("could not guard against a second start: {e}"),
        }
    }
    #[cfg(not(unix))]
    let _ = (user_data, send);
    Some(later)
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use futures::StreamExt;

    #[test]
    fn a_second_claim_wakes_the_first() {
        // a socket path has to be short
        let dir = std::env::temp_dir().join(format!("arctri-one-{}", std::process::id()));
        std::fs::create_dir_all(&dir).unwrap();
        let mut first = claim(&dir).unwrap();
        assert!(claim(&dir).is_none());
        assert_eq!(futures::executor::block_on(first.next()), Some(()));
        let _ = std::fs::remove_dir_all(&dir);
    }
}
