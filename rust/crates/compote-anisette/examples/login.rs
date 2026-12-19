//! Logs in to Apple with headers from this crate: the end-to-end check of local Anisette.
//!
//!     cargo run -p compote-anisette --example login [apple-id]
//!     cargo run -p compote-anisette --example login -- --serve      (the server alone)
//!     cargo run -p compote-anisette --example login -- --provision  (provisioning through
//!                                                                   it, no Apple ID)
//!
//! It serves the anisette-v3 protocol on 127.0.0.1 from this crate, and points
//! isideload's GrandSlam login at it, so every `X-Apple-I-MD` / `X-Apple-I-MD-M` Apple
//! receives is generated here. The password and the 2FA code are read from the
//! terminal and go only to Apple. The provisioned identity stays in memory.

use std::io::{BufRead, Read, Write};
use std::net::{TcpListener, TcpStream};
use std::time::Duration;

use base64::Engine as _;
use base64::engine::general_purpose::STANDARD;
use compote_anisette::{Anisette, Error};
use std::sync::Arc;

use isideload::anisette::remote_v3::RemoteV3AnisetteProvider;
use isideload::anisette::{AnisetteClientInfo, AnisetteDataResponse, AnisetteProvider};
use isideload::auth::apple_account::{
    AppleAccount, TwoFactorCallbackParams, TwoFactorCallbackResponse,
};
use isideload::auth::grandslam::GrandSlam;
use isideload::util::storage::InMemoryStorage;
use serde_json::{Value, json};
use tungstenite::Message;

/// What a Mac reports when ADI has no routing info of its own to give.
const ROUTING_INFO: &str = "17106176";

fn main() -> Result<(), Box<dyn std::error::Error>> {
    // isideload's reqwest is built without a rustls provider of its own.
    let _ = rustls::crypto::aws_lc_rs::default_provider().install_default();
    let anisette = Anisette::load()?;
    let listener = TcpListener::bind("127.0.0.1:0")?;
    let url = format!("http://{}", listener.local_addr()?);
    eprintln!("local anisette-v3 server on {url}");
    if std::env::args().nth(1).as_deref() == Some("--serve") {
        serve(listener, anisette);
        return Ok(());
    }
    let server = anisette.clone();
    std::thread::spawn(move || serve(listener, server));

    if std::env::args().nth(1).as_deref() == Some("--provision") {
        return provision_only(&anisette, &url);
    }
    let apple_id = match std::env::args().nth(1) {
        Some(id) => id,
        None => prompt("Apple ID: ")?,
    };
    let password = rpassword::prompt_password("Password: ")?;

    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime
        .block_on(async move {
            let provider = provider(&anisette, &url)?;
            let mut account = AppleAccount::builder(&apple_id)
                .anisette_provider(provider)
                .build()
                .await?;
            account.login(&password, two_factor).await?;
            match account.get_name() {
                Ok((first, last)) => println!("LOGIN SUCCEEDED: signed in as {first} {last}"),
                Err(_) => println!("LOGIN SUCCEEDED"),
            }
            Ok::<_, rootcause::Report>(())
        })
        .map_err(|report| format!("{report}"))?;
    Ok(())
}

fn provider(anisette: &Anisette, url: &str) -> Result<RemoteV3AnisetteProvider, rootcause::Report> {
    let system = anisette.system();
    Ok(
        RemoteV3AnisetteProvider::new(url, Box::new(InMemoryStorage::new()), "0".to_string())?
            .set_client_info_override(Some(AnisetteClientInfo {
                client_info: system.client_info(),
                user_agent: system.akd_user_agent(),
            })),
    )
}

/// isideload's own anisette-v3 client provisions through the local server, then fetches
/// headers: the same path as the login, up to the password.
fn provision_only(anisette: &Anisette, url: &str) -> Result<(), Box<dyn std::error::Error>> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    runtime
        .block_on(async {
            let mut provider = provider(anisette, url)?;
            let client_info = provider.get_client_info().await?;
            let grandslam = Arc::new(GrandSlam::new(client_info, false, None).await?);
            provider.provision(&grandslam, false).await?;
            match provider.get_anisette_data().await? {
                AnisetteDataResponse::Data(data) => {
                    let headers = data.get_headers();
                    println!(
                        "PROVISIONED: isideload received {} anisette headers from the local server",
                        headers.len()
                    );
                }
                _ => println!("NOT PROVISIONED"),
            }
            Ok::<_, rootcause::Report>(())
        })
        .map_err(|report| format!("{report}"))?;
    Ok(())
}

fn prompt(label: &str) -> std::io::Result<String> {
    eprint!("{label}");
    std::io::stderr().flush()?;
    let mut line = String::new();
    std::io::stdin().lock().read_line(&mut line)?;
    Ok(line.trim().to_string())
}

async fn two_factor(
    params: TwoFactorCallbackParams,
) -> Result<TwoFactorCallbackResponse, rootcause::Report> {
    if let Some(error) = params.last_error {
        eprintln!("2FA: {error}");
    }
    let code = prompt("Verification code shown on your trusted device (empty to send an SMS): ")?;
    if !code.is_empty() {
        return Ok(TwoFactorCallbackResponse::SubmitCode(code));
    }
    for number in &params.numbers {
        eprintln!("  {number:?}");
    }
    let id = prompt("Trusted phone number id: ")?;
    Ok(TwoFactorCallbackResponse::SendSms(id.parse().unwrap_or(1)))
}

/// Serves one connection at a time: ADI contexts stay on this thread.
fn serve(listener: TcpListener, anisette: Anisette) {
    for stream in listener.incoming().flatten() {
        if let Err(error) = handle(stream, &anisette) {
            eprintln!("anisette server: {error}");
        }
    }
}

fn handle(mut stream: TcpStream, anisette: &Anisette) -> Result<(), Box<dyn std::error::Error>> {
    stream.set_read_timeout(Some(Duration::from_secs(120)))?;
    let mut head = [0u8; 64];
    let count = stream.peek(&mut head)?;
    if head[..count].starts_with(b"GET /v3/provisioning_session") {
        return provisioning_session(tungstenite::accept(stream)?, anisette);
    }
    let (request_line, body) = read_request(&mut stream)?;
    let reply = if request_line.starts_with("GET /v3/client_info") {
        let system = anisette.system();
        json!({ "client_info": system.client_info(), "user_agent": system.akd_user_agent() })
    } else if request_line.starts_with("POST /v3/get_headers") {
        get_headers(anisette, &serde_json::from_slice(&body)?)
    } else {
        stream.write_all(
            b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
        )?;
        return Ok(());
    };
    let body = reply.to_string();
    write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{body}",
        body.len()
    )?;
    Ok(())
}

fn read_request(stream: &mut TcpStream) -> std::io::Result<(String, Vec<u8>)> {
    let mut data = vec![];
    let mut buffer = [0u8; 4096];
    let header_end = loop {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            return Err(std::io::ErrorKind::UnexpectedEof.into());
        }
        data.extend_from_slice(&buffer[..count]);
        if let Some(end) = data.windows(4).position(|w| w == b"\r\n\r\n") {
            break end + 4;
        }
    };
    let head = String::from_utf8_lossy(&data[..header_end]).to_string();
    let length = head
        .lines()
        .find_map(|line| {
            let (name, value) = line.split_once(':')?;
            name.eq_ignore_ascii_case("content-length")
                .then(|| value.trim().parse::<usize>().ok())?
        })
        .unwrap_or(0);
    while data.len() < header_end + length {
        let count = stream.read(&mut buffer)?;
        if count == 0 {
            break;
        }
        data.extend_from_slice(&buffer[..count]);
    }
    let request_line = head.lines().next().unwrap_or_default().to_string();
    Ok((request_line, data[header_end..].to_vec()))
}

fn identifier(value: &Value) -> Result<[u8; 16], Error> {
    let bytes = value
        .as_str()
        .and_then(|text| STANDARD.decode(text).ok())
        .ok_or_else(|| Error::from_message("invalid identifier"))?;
    bytes
        .try_into()
        .map_err(|_| Error::from_message("identifier is not 16 bytes"))
}

fn get_headers(anisette: &Anisette, request: &Value) -> Value {
    let result = (|| {
        let id = identifier(&request["identifier"])?;
        let state = request["adi_pb"]
            .as_str()
            .and_then(|text| STANDARD.decode(text).ok())
            .ok_or_else(|| Error::from_message("invalid adi_pb"))?;
        anisette.open(id, &state)?.request_otp()
    })();
    match result {
        Ok(otp) => json!({
            "result": "Headers",
            "X-Apple-I-MD": STANDARD.encode(&otp.password),
            "X-Apple-I-MD-M": STANDARD.encode(&otp.machine_id),
            "X-Apple-I-MD-RINFO": ROUTING_INFO,
        }),
        Err(error) => {
            eprintln!("anisette server: get_headers: {error}");
            json!({ "result": "GetHeadersError", "message": error.to_string() })
        }
    }
}

fn provisioning_session(
    mut socket: tungstenite::WebSocket<TcpStream>,
    anisette: &Anisette,
) -> Result<(), Box<dyn std::error::Error>> {
    let send = |socket: &mut tungstenite::WebSocket<TcpStream>, value: Value| {
        socket.send(Message::text(value.to_string()))
    };
    let receive = |socket: &mut tungstenite::WebSocket<TcpStream>| -> Result<Value, Box<dyn std::error::Error>> {
        loop {
            match socket.read()? {
                Message::Text(text) => return Ok(serde_json::from_str(&text)?),
                Message::Close(_) => return Err("provisioning socket closed".into()),
                _ => continue,
            }
        }
    };
    send(&mut socket, json!({ "result": "GiveIdentifier" }))?;
    let id = match identifier(&receive(&mut socket)?["identifier"]) {
        Ok(id) => id,
        Err(_) => {
            send(&mut socket, json!({ "result": "InvalidIdentifier" }))?;
            return Ok(());
        }
    };
    send(
        &mut socket,
        json!({ "result": "GiveStartProvisioningData" }),
    )?;
    let spim = receive(&mut socket)?["spim"]
        .as_str()
        .and_then(|t| STANDARD.decode(t).ok())
        .unwrap_or_default();
    let mut exchange_error = None;
    let outcome = anisette.provision(id, &spim, |cpim| {
        let mut step = || -> Result<(Vec<u8>, Vec<u8>), Box<dyn std::error::Error>> {
            send(
                &mut socket,
                json!({ "result": "GiveEndProvisioningData", "cpim": STANDARD.encode(cpim) }),
            )?;
            let reply = receive(&mut socket)?;
            let field = |name: &str| {
                reply[name]
                    .as_str()
                    .and_then(|t| STANDARD.decode(t).ok())
                    .unwrap_or_default()
            };
            Ok((field("ptm"), field("tk")))
        };
        step().map_err(|error| {
            let message = error.to_string();
            exchange_error = Some(message.clone());
            Error::from_message(message)
        })
    });
    match outcome {
        Ok(state) => {
            eprintln!("anisette server: identity provisioned");
            send(
                &mut socket,
                json!({ "result": "ProvisioningSuccess", "adi_pb": STANDARD.encode(state) }),
            )?;
        }
        Err(error) => {
            eprintln!("anisette server: provisioning failed: {error}");
            let kind = if exchange_error.is_some() {
                "EndProvisioningError"
            } else {
                "StartProvisioningError"
            };
            send(
                &mut socket,
                json!({ "result": kind, "message": error.to_string() }),
            )?;
        }
    }
    let _ = socket.close(None);
    let _ = socket.flush();
    Ok(())
}
