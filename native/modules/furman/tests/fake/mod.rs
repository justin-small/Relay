//! A Furman chain played over TCP, answering as the command set (rev. 2-10-14) writes its replies.

use std::sync::{Arc, Mutex};

use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::net::{TcpListener, TcpStream};
use tokio::sync::{mpsc, Semaphore};

#[derive(Clone, Debug)]
pub struct Sequencer {
    pub protect: &'static str,
    pub alarm: bool,
    pub key: &'static str,
    pub outlets: [bool; 3],
}

impl Default for Sequencer {
    fn default() -> Self {
        Self { protect: "OK", alarm: false, key: "REM", outlets: [false, true, false] }
    }
}

#[derive(Debug)]
pub struct Chain {
    pub units: Vec<Sequencer>,
    /// Says nothing at all.
    pub silent: bool,
    /// Sent before the next reply.
    pub event: Option<&'static str>,
    /// Refuses every `!` command.
    pub conflict: bool,
}

pub struct Fake {
    pub port: u16,
    pub chain: Arc<Mutex<Chain>>,
    /// Every request as it arrives, without its CR.
    pub heard: mpsc::UnboundedReceiver<String>,
    /// While closed to permits, no reply is sent.
    pub gate: Arc<Semaphore>,
    pub held: Arc<Mutex<bool>>,
}

fn word(on: bool) -> &'static str {
    if on {
        "ON"
    } else {
        "OFF"
    }
}

fn answer(chain: &mut Chain, request: &str) -> String {
    let mut words = request.split(' ');
    let verb = words.next().unwrap_or("");
    let numbers: Vec<usize> = words.filter_map(|w| w.parse().ok()).collect();
    let n = numbers.first().copied().unwrap_or(0);
    let last = chain.units.len() - 1;
    let roll = |end: &str| {
        let lines: String = (0..=last).map(|i| format!("$ACK {i},CN-{}{}\r", if i == 0 { "1800S" } else { "2400S" }, if i == last { ",LAST" } else { "" })).collect();
        lines + end
    };
    if verb == "?ROLLCALL" {
        return roll("\x04");
    }
    if verb == "!ENUMERATE" {
        return roll("");
    }
    if let Some(name) = verb.strip_prefix('!') {
        if chain.conflict {
            return "$COMMAND CONFLICT\r".to_owned();
        }
        let whole = numbers.is_empty();
        return match verb {
            "!SEQ_ON" | "!SEQ_OFF" => {
                let on = verb == "!SEQ_ON";
                for (i, unit) in chain.units.iter_mut().enumerate() {
                    if whole || i == n {
                        unit.outlets = [on; 3];
                    }
                }
                let done = format!("{name}_DONE");
                if whole {
                    format!("${done}\r")
                } else {
                    format!("$ACK {n} ,{done}\r")
                }
            }
            "!ALL_OFF" => {
                chain.units[n].outlets = [false; 3];
                format!("$ACK {n}, ALL_OFF\r")
            }
            "!BANK_ON" | "!BANK_OFF" => {
                chain.units[n].outlets[numbers[1] - 1] = verb == "!BANK_ON";
                format!("$ACK {n}, {name} {} =ON\r", numbers[1])
            }
            _ => "$INVALID PARAMETER\r".to_owned(),
        };
    }
    let Some(unit) = chain.units.get(n) else { return "$INVALID PARAMETER\r".to_owned() };
    let banks = format!("BANK1={}\rBANK2={}\rBANK3={}\r", word(unit.outlets[0]), word(unit.outlets[1]), word(unit.outlets[2]));
    match verb {
        "?STATUS" => format!(
            "$ACK {n}, STATUS\rSEQ={}\rPROTECT={}\rEVS=OFF\rSMP RLY=ON\rALARM={}\r{banks}REMOTE=0V\rPUSHBUTTON=OFF\rSECLINK=OK\rUART0 PER=0.00%\rUART1 PER=0%\r\x04",
            if n == 0 { "PRIM" } else { "SEC" },
            unit.protect,
            word(unit.alarm),
        ),
        "?SETTINGS" => format!("$ACK {n},SETTINGS\rPOT ADJ=6%\rDIP MODE=MOM\rDIP SEQ=PRIM\rKEY={}\r<EOT>\r", unit.key),
        "?VOLTAGE" => format!("$ACK {n} VOLTAGE=118.3\r\x04"),
        "?CURRENT" => format!("$ACK {n}, CURRENT=2.4\r\x04"),
        // No `<EOT>`: the number is all there is to wait for.
        "?POWER" => format!("$ACK {n}, WATTS=1325\r"),
        "?ID" => format!("$ACK {n}, ID\rFURMAN\rCN-1800S\r1234567890123{n}\r1.1.1\rFri Mar 16 10:47:00 2012\r\x04"),
        _ => "$INVALID PARAMETER\r".to_owned(),
    }
}

async fn serve(mut socket: TcpStream, chain: Arc<Mutex<Chain>>, heard: mpsc::UnboundedSender<String>, gate: Arc<Semaphore>, held: Arc<Mutex<bool>>) {
    let mut buffer = Vec::new();
    let mut chunk = [0; 256];
    loop {
        while let Some(end) = buffer.iter().position(|b| *b == b'\r') {
            let line: Vec<u8> = buffer.drain(..=end).collect();
            let request = String::from_utf8_lossy(&line[..end]).into_owned();
            let _ = heard.send(request.clone());
            let holding = *held.lock().unwrap();
            if holding {
                gate.acquire().await.unwrap().forget();
            }
            let reply = {
                let mut chain = chain.lock().unwrap();
                if chain.silent {
                    continue;
                }
                let event = chain.event.take().map_or_else(String::new, |e| format!("{e}\r"));
                event + &answer(&mut chain, &request)
            };
            // In pieces, as a serial server passes a slow line on.
            for piece in reply.as_bytes().chunks(7) {
                if socket.write_all(piece).await.is_err() {
                    return;
                }
            }
        }
        match socket.read(&mut chunk).await {
            Ok(0) | Err(_) => return,
            Ok(n) => buffer.extend_from_slice(&chunk[..n]),
        }
    }
}

impl Fake {
    pub async fn start(units: usize) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.unwrap();
        let port = listener.local_addr().unwrap().port();
        let chain = Arc::new(Mutex::new(Chain { units: vec![Sequencer::default(); units], silent: false, event: None, conflict: false }));
        let (send, heard) = mpsc::unbounded_channel();
        let gate = Arc::new(Semaphore::new(0));
        let held = Arc::new(Mutex::new(false));
        let (served, opened, holding) = (Arc::clone(&chain), Arc::clone(&gate), Arc::clone(&held));
        tokio::spawn(async move {
            while let Ok((socket, _)) = listener.accept().await {
                tokio::spawn(serve(socket, Arc::clone(&served), send.clone(), Arc::clone(&opened), Arc::clone(&holding)));
            }
        });
        Self { port, chain, heard, gate, held }
    }

    /// What has arrived since the last call.
    pub fn take(&mut self) -> Vec<String> {
        std::iter::from_fn(|| self.heard.try_recv().ok()).collect()
    }
}
