use std::io::{ErrorKind, Read, Write};
use std::net::TcpListener;
use std::process::Command;

#[test]
fn private_hosts_setting_lets_a_proxy_resolve_names() {
    let proxy = TcpListener::bind("127.0.0.1:0").unwrap();
    let address = format!("http://{}", proxy.local_addr().unwrap());
    let transcribe = |url: &str, allow: &str| {
        let mut command = Command::new(env!("CARGO_BIN_EXE_aurascribe"));
        command
            .args(["transcribe", url, "--out", "-"])
            .env("GEMINI_API_KEY", "placeholder")
            .env("AURASCRIBE_ALLOW_PRIVATE_HOSTS", allow);
        for name in ["HTTP_PROXY", "http_proxy"] {
            command.env(name, &address);
        }
        for name in ["NO_PROXY", "no_proxy", "REQUEST_METHOD"] {
            command.env_remove(name);
        }
        String::from_utf8(command.output().unwrap().stderr).unwrap()
    };

    let named = "http://only-by-proxy.invalid/a.mp3";
    let error = transcribe(named, "");
    assert!(error.contains("proxy can resolve it, set AURASCRIBE_ALLOW_PRIVATE_HOSTS=1"));
    for local in ["http://127.0.0.1:1/a.mp3", "http://media.localhost/a.mp3"] {
        assert!(transcribe(local, "").contains("private or local"));
    }
    proxy.set_nonblocking(true).unwrap();
    assert_eq!(proxy.accept().unwrap_err().kind(), ErrorKind::WouldBlock);
    proxy.set_nonblocking(false).unwrap();

    let server = std::thread::spawn(move || {
        let (mut stream, _) = proxy.accept().unwrap();
        let mut request = [0; 2048];
        let count = stream.read(&mut request).unwrap();
        stream
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n")
            .unwrap();
        String::from_utf8_lossy(&request[..count]).into_owned()
    });
    assert!(transcribe(named, "1").contains("HTTP 404"));
    assert!(server.join().unwrap().starts_with(&format!("GET {named} ")));
}
