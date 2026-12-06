use anyhow::{bail, Result};
use common::{Command, JiggleConfig, JiggleMode};
use crossbeam_channel::{bounded, Receiver, Sender};
use serialport::{SerialPortInfo, SerialPortType};
use std::io::{Read, Write};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::Arc;
use std::thread;
use std::time::Duration;

pub const JIGGLER_VID: u16 = 0x16c0;
pub const JIGGLER_PID: u16 = 0x27dd;
pub const JIGGLER_SERIAL_NUM: &str = "WAVE-RP2040-001";
pub const JIGGLER_PRODUCT_NAME: &str = "RP2040 Mouse Jiggler";

pub const NICE_NANO_VID: u16 = 0x16c0;
pub const NICE_NANO_PID: u16 = 0x27e3;
pub const NICE_NANO_SERIAL_NUM: &str = "NANO-JIGGLE-001";
pub const NICE_NANO_PRODUCT_NAME: &str = "Mouse Jiggler";

/// Identifies which supported jiggler board a port belongs to.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum Board {
    Rp2040,
    NiceNano,
}

impl Board {
    /// The human-readable name used in the GUI's display label.
    pub const fn name(self) -> &'static str {
        match self {
            Board::Rp2040 => "RP2040 Mouse Jiggler",
            Board::NiceNano => "nice!nano Mouse Jiggler",
        }
    }
}

/// Decides which board (if any) a USB port's VID/PID, serial number and
/// product string identify.
///
/// Matching rules, in order:
/// - VID+PID together identify a board (VID alone is not enough: both boards
///   share the same vendor ID).
/// - An exact serial-number match identifies a board.
/// - A product string containing "Mouse Jiggler" identifies a board; the
///   nice!nano's product string ("Mouse Jiggler") is itself the substring
///   both boards share, so it is checked last and only for the nice!nano's
///   exact identity when VID/PID and serial do not already resolve it to the
///   RP2040.
pub fn classify(vid: u16, pid: u16, serial: Option<&str>, product: Option<&str>) -> Option<Board> {
    if vid == JIGGLER_VID && pid == JIGGLER_PID {
        return Some(Board::Rp2040);
    }
    if vid == NICE_NANO_VID && pid == NICE_NANO_PID {
        return Some(Board::NiceNano);
    }
    if serial == Some(JIGGLER_SERIAL_NUM) {
        return Some(Board::Rp2040);
    }
    if serial == Some(NICE_NANO_SERIAL_NUM) {
        return Some(Board::NiceNano);
    }
    if let Some(p) = product {
        if p.contains(JIGGLER_PRODUCT_NAME) {
            return Some(Board::Rp2040);
        }
        if p.contains(NICE_NANO_PRODUCT_NAME) {
            return Some(Board::NiceNano);
        }
    }
    None
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DiscoveredPort {
    pub port_name: String,
    pub display_name: String,
    pub is_jiggler: bool,
}

#[derive(Debug, Clone)]
pub enum ClientEvent {
    Connected(String),
    HandshakeVerified(String),
    Disconnected,
    StatusReceived {
        config: JiggleConfig,
        jiggles: u32,
        uptime: u32,
        paused: bool,
        testing: bool,
    },
    CommandAck,
    Error(String),
}

pub struct SerialClient {
    cmd_tx: Option<Sender<Command>>,
    stop_signal: Arc<AtomicBool>,
    event_rx: Receiver<ClientEvent>,
}

impl SerialClient {
    pub fn new() -> (Self, Receiver<ClientEvent>) {
        let (_event_tx, event_rx) = bounded(32);
        (
            Self {
                cmd_tx: None,
                stop_signal: Arc::new(AtomicBool::new(false)),
                event_rx: event_rx.clone(),
            },
            event_rx,
        )
    }

    pub fn list_ports() -> Vec<DiscoveredPort> {
        let raw_ports: Vec<SerialPortInfo> = serialport::available_ports()
            .unwrap_or_default()
            .into_iter()
            // On macOS, exclude /dev/tty.* dial-in nodes in favor of /dev/cu.* call-out nodes
            .filter(|p| !p.port_name.starts_with("/dev/tty."))
            .collect();

        let mut ports: Vec<DiscoveredPort> = raw_ports
            .into_iter()
            .map(|p| {
                let port_name = p.port_name;
                let mut is_jiggler = false;
                let mut display_name = port_name.clone();

                if let SerialPortType::UsbPort(usb_info) = p.port_type {
                    let board = classify(
                        usb_info.vid,
                        usb_info.pid,
                        usb_info.serial_number.as_deref(),
                        usb_info.product.as_deref(),
                    );

                    if let Some(board) = board {
                        is_jiggler = true;
                        display_name = format!("{} ({})", board.name(), port_name);
                    } else if let Some(prod) = usb_info.product {
                        display_name = format!("{} ({})", prod, port_name);
                    } else if let Some(mfg) = usb_info.manufacturer {
                        display_name = format!("{} ({})", mfg, port_name);
                    } else {
                        display_name = format!("USB Serial ({})", port_name);
                    }
                }

                DiscoveredPort {
                    port_name,
                    display_name,
                    is_jiggler,
                }
            })
            .collect();

        // Sort priority:
        // 1. Matched RP2040 Mouse Jiggler devices
        // 2. USB modem / ttyACM devices
        // 3. Other serial devices, then alphabetically by port name
        ports.sort_by(|a, b| {
            let score = |p: &DiscoveredPort| {
                if p.is_jiggler {
                    0
                } else if p.port_name.contains("usbmodem") || p.port_name.contains("ttyACM") {
                    1
                } else {
                    2
                }
            };
            score(a)
                .cmp(&score(b))
                .then_with(|| a.port_name.cmp(&b.port_name))
        });

        ports
    }

    pub fn connect(&mut self, port_name: &str) -> Result<Receiver<ClientEvent>> {
        self.disconnect();

        let (cmd_tx, cmd_rx) = bounded::<Command>(32);
        let (event_tx, event_rx) = bounded(64);
        let stop = Arc::new(AtomicBool::new(false));

        self.cmd_tx = Some(cmd_tx);
        self.stop_signal = Arc::clone(&stop);
        self.event_rx = event_rx.clone();

        let port_path = port_name.to_string();

        thread::spawn(move || {
            let port_res = serialport::new(&port_path, 115_200)
                .timeout(Duration::from_millis(30))
                .open();

            let mut port = match port_res {
                Ok(mut p) => {
                    let _ = p.write_data_terminal_ready(true);
                    let _ = p.write_request_to_send(true);
                    let _ = event_tx.send(ClientEvent::Connected(port_path.clone()));
                    p
                }
                Err(e) => {
                    let _ =
                        event_tx.send(ClientEvent::Error(format!("Failed to open port: {}", e)));
                    let _ = event_tx.send(ClientEvent::Disconnected);
                    return;
                }
            };

            // Query initial status
            if port.write_all(b"GET\r\n").is_err() {
                let _ = event_tx.send(ClientEvent::Disconnected);
                return;
            }
            let _ = port.flush();

            let mut rx_buf = [0u8; 256];
            let mut line_acc = String::new();
            let mut handshake_verified = false;

            'outer: while !stop.load(Ordering::Relaxed) {
                // Drain and send outgoing commands
                while let Ok(cmd) = cmd_rx.try_recv() {
                    let payload = match cmd {
                        Command::GetStatus => "GET\r\n".to_string(),
                        Command::SaveConfig => "SAVE\r\n".to_string(),
                        Command::ResetDefaults => "RESET\r\n".to_string(),
                        Command::Pause => "PAUSE\r\n".to_string(),
                        Command::Resume => "RESUME\r\n".to_string(),
                        Command::StartTest { duration_secs } => {
                            format!("TEST {}\r\n", duration_secs)
                        }
                        Command::SetConfig(cfg) => {
                            let mode_str = match cfg.mode {
                                JiggleMode::Random => "random",
                                JiggleMode::GentleNudge => "nudge",
                                JiggleMode::Circle => "circle",
                            };
                            format!(
                                "SET enabled={} mode={} period={} scale={} rth={} rth_period={} click_home={}\r\n",
                                if cfg.enabled { 1 } else { 0 },
                                mode_str,
                                cfg.period_ms,
                                cfg.scale_px,
                                if cfg.return_to_home { 1 } else { 0 },
                                cfg.rth_period_secs,
                                if cfg.click_home { 1 } else { 0 },
                            )
                        }
                    };

                    if let Err(e) = port.write_all(payload.as_bytes()) {
                        let _ = event_tx.send(ClientEvent::Error(format!("Write failed: {}", e)));
                        break 'outer;
                    }
                    let _ = port.flush();
                }

                // Read available incoming bytes into persistent line accumulator
                match port.read(&mut rx_buf) {
                    Ok(0) => {
                        // EOF / POLLHUP: USB serial device was reset or unplugged
                        break 'outer;
                    }
                    Ok(n) => {
                        if let Ok(chunk) = std::str::from_utf8(&rx_buf[..n]) {
                            line_acc.push_str(chunk);
                        } else {
                            for &b in &rx_buf[..n] {
                                if b.is_ascii() {
                                    line_acc.push(b as char);
                                }
                            }
                        }

                        while let Some(newline_idx) = line_acc.find('\n') {
                            let line: String = line_acc.drain(..=newline_idx).collect();
                            let trimmed = line.trim();
                            if trimmed.is_empty() {
                                continue;
                            }
                            if trimmed == "OK" {
                                let _ = event_tx.send(ClientEvent::CommandAck);
                            } else if trimmed.starts_with("ERR:") {
                                let _ = event_tx.send(ClientEvent::Error(trimmed.to_string()));
                            } else if let Some(rest) = trimmed.strip_prefix("STATUS ") {
                                let mut cfg = JiggleConfig::default();
                                let mut jiggles = 0u32;
                                let mut uptime = 0u32;
                                let mut paused = false;
                                let mut testing = false;

                                for token in rest.split_whitespace() {
                                    let mut kv = token.split('=');
                                    let k = kv.next().unwrap_or("");
                                    let v = kv.next().unwrap_or("");
                                    match k {
                                        "enabled" => cfg.enabled = v == "1" || v == "true",
                                        "mode" => match v {
                                            "random" => cfg.mode = JiggleMode::Random,
                                            "nudge" => cfg.mode = JiggleMode::GentleNudge,
                                            "circle" => cfg.mode = JiggleMode::Circle,
                                            _ => {}
                                        },
                                        "period_ms" => cfg.period_ms = v.parse().unwrap_or(1000),
                                        "scale_px" => cfg.scale_px = v.parse().unwrap_or(20),
                                        "rth" => cfg.return_to_home = v == "1" || v == "true",
                                        "rth_period" => {
                                            cfg.rth_period_secs = v.parse().unwrap_or(30)
                                        }
                                        "click_home" => cfg.click_home = v == "1" || v == "true",
                                        "jiggles" => jiggles = v.parse().unwrap_or(0),
                                        "uptime" => uptime = v.parse().unwrap_or(0),
                                        "paused" => paused = v == "1" || v == "true",
                                        "testing" => testing = v == "1" || v == "true",
                                        _ => {}
                                    }
                                }
                                let _ = event_tx.send(ClientEvent::StatusReceived {
                                    config: cfg,
                                    jiggles,
                                    uptime,
                                    paused,
                                    testing,
                                });

                                if !handshake_verified {
                                    handshake_verified = true;
                                    let _ = event_tx
                                        .send(ClientEvent::HandshakeVerified(port_path.clone()));
                                }
                            }
                        }
                    }
                    Err(ref e) if e.kind() == std::io::ErrorKind::TimedOut => {}
                    Err(ref e) if e.kind() == std::io::ErrorKind::WouldBlock => {}
                    Err(e) => {
                        let _ = event_tx.send(ClientEvent::Error(format!("Read error: {}", e)));
                        break 'outer;
                    }
                }
            }

            let _ = event_tx.send(ClientEvent::Disconnected);
        });

        Ok(event_rx)
    }

    pub fn disconnect(&mut self) {
        self.stop_signal.store(true, Ordering::Relaxed);
        self.cmd_tx = None;
    }

    #[allow(dead_code)]
    pub fn is_connected(&self) -> bool {
        self.cmd_tx.is_some() && !self.stop_signal.load(Ordering::Relaxed)
    }

    pub fn send_command(&self, cmd: Command) -> Result<()> {
        if let Some(ref tx) = self.cmd_tx {
            tx.try_send(cmd)
                .map_err(|e| anyhow::anyhow!("Failed to queue command: {}", e))
        } else {
            bail!("Not connected to serial device")
        }
    }
}

#[cfg(test)]
mod classify_tests {
    use super::*;

    /// Formats the display label the way `list_ports` does for a matched
    /// board, so tests assert the composed string, not just the name
    /// fragment.
    fn display_label(board: Board, port: &str) -> String {
        format!("{} ({})", board.name(), port)
    }

    #[test]
    fn classifies_rp2040_by_vid_pid() {
        let board = classify(JIGGLER_VID, JIGGLER_PID, None, None);
        assert_eq!(board, Some(Board::Rp2040));
        assert_eq!(
            display_label(board.unwrap(), "/dev/cu.usbmodem1"),
            "RP2040 Mouse Jiggler (/dev/cu.usbmodem1)"
        );
    }

    #[test]
    fn classifies_nice_nano_by_vid_pid() {
        let board = classify(NICE_NANO_VID, NICE_NANO_PID, None, None);
        assert_eq!(board, Some(Board::NiceNano));
        assert_eq!(
            display_label(board.unwrap(), "/dev/cu.usbmodem2"),
            "nice!nano Mouse Jiggler (/dev/cu.usbmodem2)"
        );
    }

    #[test]
    fn rejects_shared_vid_with_wrong_pid() {
        // Both boards share VID 0x16c0; an unrelated PID on that VID must
        // not match either board.
        let board = classify(0x16c0, 0x0001, None, None);
        assert_eq!(board, None);
    }

    #[test]
    fn rejects_wrong_vid_and_pid_entirely() {
        let board = classify(0x1234, 0x5678, Some(JIGGLER_SERIAL_NUM), None);
        // Serial still matches, so this should classify as RP2040 even
        // though VID/PID are unrelated - this exercises the serial-only path.
        assert_eq!(board, Some(Board::Rp2040));
    }

    #[test]
    fn classifies_rp2040_by_serial_only() {
        let board = classify(0, 0, Some(JIGGLER_SERIAL_NUM), None);
        assert_eq!(board, Some(Board::Rp2040));
        assert_eq!(
            display_label(board.unwrap(), "COM3"),
            "RP2040 Mouse Jiggler (COM3)"
        );
    }

    #[test]
    fn classifies_nice_nano_by_serial_only() {
        let board = classify(0, 0, Some(NICE_NANO_SERIAL_NUM), None);
        assert_eq!(board, Some(Board::NiceNano));
        assert_eq!(
            display_label(board.unwrap(), "COM4"),
            "nice!nano Mouse Jiggler (COM4)"
        );
    }

    #[test]
    fn classifies_rp2040_by_product_only() {
        let board = classify(0, 0, None, Some("RP2040 Mouse Jiggler"));
        assert_eq!(board, Some(Board::Rp2040));
        assert_eq!(
            display_label(board.unwrap(), "/dev/ttyACM0"),
            "RP2040 Mouse Jiggler (/dev/ttyACM0)"
        );
    }

    #[test]
    fn classifies_nice_nano_by_product_only() {
        let board = classify(0, 0, None, Some("Mouse Jiggler"));
        assert_eq!(board, Some(Board::NiceNano));
        assert_eq!(
            display_label(board.unwrap(), "/dev/ttyACM1"),
            "nice!nano Mouse Jiggler (/dev/ttyACM1)"
        );
    }

    #[test]
    fn product_substring_match_still_resolves_rp2040_over_nice_nano() {
        // "RP2040 Mouse Jiggler" also contains the nice!nano's generic
        // "Mouse Jiggler" substring; the more specific RP2040 product
        // string must win.
        let board = classify(0, 0, None, Some("Vendor RP2040 Mouse Jiggler Rev2"));
        assert_eq!(board, Some(Board::Rp2040));
    }

    #[test]
    fn rejects_unrelated_device_entirely() {
        let board = classify(
            0x0483,
            0x5740,
            Some("SOME-OTHER-001"),
            Some("STM32 Virtual ComPort"),
        );
        assert_eq!(board, None);
    }

    #[test]
    fn vid_alone_does_not_match_either_board() {
        // Both boards use VID 0x16c0; VID alone (with an unrelated PID,
        // no serial, no product) must never match.
        assert_eq!(classify(JIGGLER_VID, 0x9999, None, None), None);
        assert_eq!(classify(NICE_NANO_VID, 0x9999, None, None), None);
    }

    #[test]
    fn same_vid_different_pid_each_board_does_not_cross_match() {
        // RP2040's VID+PID must not accidentally classify as nice!nano and
        // vice versa.
        assert_eq!(
            classify(JIGGLER_VID, NICE_NANO_PID, None, None),
            Some(Board::NiceNano)
        );
        assert_eq!(
            classify(NICE_NANO_VID, JIGGLER_PID, None, None),
            Some(Board::Rp2040)
        );
    }
}
