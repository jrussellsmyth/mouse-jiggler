#![cfg_attr(target_arch = "arm", no_std)]
#![cfg_attr(target_arch = "arm", no_main)]

pub mod identity;

#[cfg(target_arch = "arm")]
mod config_store;

#[cfg(not(target_arch = "arm"))]
fn main() {
    // Host build: exercises the shared core so the crate has a checkable
    // surface without linking any hardware code.
    let mut engine = firmware_core::JigglerEngine::new(common::JiggleConfig::default());
    engine.on_jiggle_start(0);
    let _ = engine.update(1000, false);
    let _ = (
        identity::VID,
        identity::PID,
        identity::PRODUCT,
        identity::SERIAL,
    );
}

#[cfg(target_arch = "arm")]
use embassy_executor::Spawner;
#[cfg(target_arch = "arm")]
use panic_halt as _;

#[cfg(target_arch = "arm")]
use embassy_nrf::bind_interrupts;
#[cfg(target_arch = "arm")]
use embassy_nrf::config::{Config as NrfConfig, HfclkSource};
#[cfg(target_arch = "arm")]
use embassy_nrf::nvmc::Nvmc;
#[cfg(target_arch = "arm")]
use embassy_nrf::peripherals::USBD;
#[cfg(target_arch = "arm")]
use embassy_nrf::usb::vbus_detect::HardwareVbusDetect;
#[cfg(target_arch = "arm")]
use embassy_nrf::usb::{self, Driver};
#[cfg(target_arch = "arm")]
use embassy_time::{Duration, Instant, Ticker};
#[cfg(target_arch = "arm")]
use embassy_usb::class::cdc_acm::{CdcAcmClass, State as CdcState};
#[cfg(target_arch = "arm")]
use embassy_usb::class::hid::{
    Config as HidConfig, HidBootProtocol, HidSubclass, HidWriter, State as HidState,
};
#[cfg(target_arch = "arm")]
use embassy_usb::{Builder, Config};
#[cfg(target_arch = "arm")]
use firmware_core::session::SessionPolicy;
#[cfg(target_arch = "arm")]
use firmware_core::JigglerEngine;
#[cfg(target_arch = "arm")]
use static_cell::StaticCell;
#[cfg(target_arch = "arm")]
use usbd_hid::descriptor::{MouseReport, SerializedDescriptor};

#[cfg(target_arch = "arm")]
bind_interrupts!(struct Irqs {
    USBD => usb::InterruptHandler<USBD>;
    CLOCK_POWER => usb::vbus_detect::InterruptHandler;
});

/// Poll interval the host uses for HID reports; matches the RP2040 build.
#[cfg(target_arch = "arm")]
const HID_POLL_MS: u8 = 10;
/// Report length for `MouseReport` over this descriptor.
#[cfg(target_arch = "arm")]
const HID_REPORT_LEN: usize = 8;
#[cfg(target_arch = "arm")]
const CDC_PACKET_LEN: u16 = 64;
/// Commands are line-delimited; matches the RP2040 build's buffer.
#[cfg(target_arch = "arm")]
const LINE_CAPACITY: usize = 128;

#[cfg(target_arch = "arm")]
type UsbDriver = Driver<'static, HardwareVbusDetect>;

#[cfg(target_arch = "arm")]
static CONFIG_DESCRIPTOR: StaticCell<[u8; 256]> = StaticCell::new();
#[cfg(target_arch = "arm")]
static BOS_DESCRIPTOR: StaticCell<[u8; 256]> = StaticCell::new();
#[cfg(target_arch = "arm")]
static MSOS_DESCRIPTOR: StaticCell<[u8; 256]> = StaticCell::new();
#[cfg(target_arch = "arm")]
static CONTROL_BUF: StaticCell<[u8; 64]> = StaticCell::new();
#[cfg(target_arch = "arm")]
static HID_STATE: StaticCell<HidState<'static>> = StaticCell::new();
#[cfg(target_arch = "arm")]
static CDC_STATE: StaticCell<CdcState<'static>> = StaticCell::new();

#[cfg(target_arch = "arm")]
#[embassy_executor::main]
async fn main(_spawner: Spawner) {
    // The default `hfclk_source` is `Internal`, which USB will not enumerate
    // against: the 32 MHz external crystal must be started explicitly
    // (`research/web.md`, CORRECTION 1).
    let mut nrf_config = NrfConfig::default();
    nrf_config.hfclk_source = HfclkSource::ExternalXtal;
    let peripherals = embassy_nrf::init(nrf_config);

    let driver = Driver::new(peripherals.USBD, Irqs, HardwareVbusDetect::new(Irqs));

    let mut config = Config::new(identity::VID, identity::PID);
    config.manufacturer = Some(identity::MANUFACTURER);
    config.product = Some(identity::PRODUCT);
    config.serial_number = Some(identity::SERIAL);
    config.max_power = 100;
    config.max_packet_size_0 = 64;
    // A composite device with an IAD. The builder panics unless these three
    // match `composite_with_iads`, and they are what the RP2040 build sets.
    config.device_class = 0xEF;
    config.device_sub_class = 0x02;
    config.device_protocol = 0x01;

    let mut builder = Builder::new(
        driver,
        config,
        CONFIG_DESCRIPTOR.init([0; 256]),
        BOS_DESCRIPTOR.init([0; 256]),
        MSOS_DESCRIPTOR.init([0; 256]),
        CONTROL_BUF.init([0; 64]),
    );

    let cdc = CdcAcmClass::new(
        &mut builder,
        CDC_STATE.init(CdcState::new()),
        CDC_PACKET_LEN,
    );
    let hid = HidWriter::<_, HID_REPORT_LEN>::new(
        &mut builder,
        HID_STATE.init(HidState::new()),
        HidConfig {
            report_descriptor: MouseReport::desc(),
            request_handler: None,
            poll_ms: HID_POLL_MS,
            max_packet_size: HID_REPORT_LEN as u16,
            hid_subclass: HidSubclass::No,
            hid_boot_protocol: HidBootProtocol::None,
        },
    );

    let mut flash = Nvmc::new(peripherals.NVMC);

    // One owner of the engine and the session state; the serial task talks to
    // it through channels rather than sharing it.
    let initial = config_store::load(&mut flash).unwrap_or_default();
    let engine = Engine {
        engine: JigglerEngine::new(initial),
        session: SessionPolicy::new(0),
        flash,
        was_jiggling: false,
    };

    static ENGINE: StaticCell<Engine> = StaticCell::new();
    let engine: &'static mut Engine = ENGINE.init(engine);

    let (cdc_tx, cdc_rx) = cdc.split();

    static USB_HANDLER: StaticCell<UsbStateHandler> = StaticCell::new();
    builder.handler(USB_HANDLER.init(UsbStateHandler));

    let mut usb = builder.build();
    let usb_fut = usb.run();
    let serial_fut = serial_task(cdc_tx, cdc_rx, &COMMANDS, &REPLIES);
    let engine_fut = engine_task(engine, &COMMANDS, &REPLIES, &REPORTS);
    let hid_fut = hid_task(hid, &REPORTS);

    embassy_futures::join::join4(usb_fut, serial_fut, engine_fut, hid_fut).await;
}

/// What the serial task asks the engine task to do.
#[cfg(target_arch = "arm")]
enum Request {
    /// A parsed command, plus the monotonic time it arrived.
    Command(common::Command),
    /// Bytes were received but no complete line yet (still host contact).
    PartialLine,
}

/// A status response, ready to send.
#[cfg(target_arch = "arm")]
struct Reply {
    text: heapless::String<256>,
}

/// What the engine task asks the HID task to emit.
#[cfg(target_arch = "arm")]
struct HidOut {
    dx: i8,
    dy: i8,
    buttons: u8,
}

#[cfg(target_arch = "arm")]
struct Engine {
    engine: JigglerEngine,
    session: SessionPolicy,
    flash: Nvmc<'static>,
    was_jiggling: bool,
}

#[cfg(target_arch = "arm")]
type Mutex = embassy_sync::blocking_mutex::raw::CriticalSectionRawMutex;

/// Serial -> engine.
#[cfg(target_arch = "arm")]
static COMMANDS: embassy_sync::channel::Channel<Mutex, Request, 8> =
    embassy_sync::channel::Channel::new();
/// Engine -> serial.
#[cfg(target_arch = "arm")]
static REPLIES: embassy_sync::channel::Channel<Mutex, Reply, 8> =
    embassy_sync::channel::Channel::new();
/// Engine -> HID.
#[cfg(target_arch = "arm")]
static REPORTS: embassy_sync::channel::Channel<Mutex, HidOut, 8> =
    embassy_sync::channel::Channel::new();

#[cfg(target_arch = "arm")]
static USB_CONFIGURED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);
#[cfg(target_arch = "arm")]
static USB_SUSPENDED: core::sync::atomic::AtomicBool = core::sync::atomic::AtomicBool::new(false);

#[cfg(target_arch = "arm")]
struct UsbStateHandler;

#[cfg(target_arch = "arm")]
impl embassy_usb::Handler for UsbStateHandler {
    fn enabled(&mut self, enabled: bool) {
        if !enabled {
            USB_CONFIGURED.store(false, core::sync::atomic::Ordering::Relaxed);
            USB_SUSPENDED.store(false, core::sync::atomic::Ordering::Relaxed);
        }
    }

    fn reset(&mut self) {
        USB_CONFIGURED.store(false, core::sync::atomic::Ordering::Relaxed);
        USB_SUSPENDED.store(false, core::sync::atomic::Ordering::Relaxed);
    }

    fn configured(&mut self, configured: bool) {
        USB_CONFIGURED.store(configured, core::sync::atomic::Ordering::Relaxed);
    }

    fn suspended(&mut self, suspended: bool) {
        USB_SUSPENDED.store(suspended, core::sync::atomic::Ordering::Relaxed);
    }
}

#[cfg(target_arch = "arm")]
async fn serial_task(
    mut tx: embassy_usb::class::cdc_acm::Sender<'static, UsbDriver>,
    mut rx: embassy_usb::class::cdc_acm::Receiver<'static, UsbDriver>,
    commands: &'static embassy_sync::channel::Channel<Mutex, Request, 8>,
    replies: &'static embassy_sync::channel::Channel<Mutex, Reply, 8>,
) {
    let mut assembler: firmware_core::framing::LineAssembler<LINE_CAPACITY> =
        firmware_core::framing::LineAssembler::new();
    let mut buf = [0u8; 64];

    // Wait for the USB host to enable the CDC ACM interface before reading;
    // on nRF52840, `read_packet` returns `EndpointError::Disabled` immediately
    // while disconnected, which would otherwise spin and starve `usb.run()`.
    rx.wait_connection().await;

    loop {
        // Select between an inbound packet and an outbound reply so a reply is
        // never delayed behind a silent host.
        let mut pending_reply: Option<Reply> = None;

        match embassy_futures::select::select(rx.read_packet(&mut buf), replies.receive()).await {
            embassy_futures::select::Either::First(Ok(len)) => {
                let mut saw_event = false;
                assembler.feed(&buf[..len], |event| {
                    saw_event = true;
                    match event {
                        firmware_core::framing::LineEvent::Line(line) => {
                            match common::parse_command(line) {
                                Ok(command) => {
                                    let _ = commands.try_send(Request::Command(command)).ok();
                                }
                                Err(error) => {
                                    let reply = Reply {
                                        text: common::serialize_response(&common::Response::Error(
                                            error,
                                        )),
                                    };
                                    let _ = replies.try_send(reply).ok();
                                }
                            }
                        }
                        firmware_core::framing::LineEvent::Overflow => {
                            let reply = Reply {
                                text: common::serialize_response(&common::Response::Error(
                                    common::make_string("line too long"),
                                )),
                            };
                            let _ = replies.try_send(reply).ok();
                        }
                    }
                });
                if !saw_event && assembler.has_partial() {
                    let _ = commands.try_send(Request::PartialLine).ok();
                }
            }
            embassy_futures::select::Either::First(Err(_)) => {
                assembler.reset();
                rx.wait_connection().await;
            }
            embassy_futures::select::Either::Second(reply) => pending_reply = Some(reply),
        }

        if let Some(reply) = pending_reply {
            write_line(&mut tx, reply.text.as_bytes()).await;
        }
    }
}

/// Write a complete protocol line to the CDC endpoint.
///
/// The chunking rule lives in `firmware_core::framing` so it is covered by host
/// tests; a `STATUS` line is ~132 bytes and `write_packet` rejects anything over
/// the 64-byte packet size, which would otherwise leave the desktop GUI's Test
/// button stuck (it mirrors `testing` from STATUS).
#[cfg(target_arch = "arm")]
async fn write_line(tx: &mut embassy_usb::class::cdc_acm::Sender<'static, UsbDriver>, line: &[u8]) {
    for packet in firmware_core::framing::frame(line, CDC_PACKET_LEN as usize) {
        if tx.write_packet(packet.bytes()).await.is_err() {
            return;
        }
    }
}

#[cfg(target_arch = "arm")]
async fn hid_task(
    mut hid: HidWriter<'static, UsbDriver, HID_REPORT_LEN>,
    reports: &'static embassy_sync::channel::Channel<Mutex, HidOut, 8>,
) {
    loop {
        let out = reports.receive().await;
        let report = MouseReport {
            buttons: out.buttons,
            x: out.dx,
            y: out.dy,
            wheel: 0,
            pan: 0,
        };
        let _ = hid.write_serialize(&report).await;
    }
}

#[cfg(target_arch = "arm")]
async fn engine_task(
    state: &'static mut Engine,
    commands: &'static embassy_sync::channel::Channel<Mutex, Request, 8>,
    replies: &'static embassy_sync::channel::Channel<Mutex, Reply, 8>,
    reports: &'static embassy_sync::channel::Channel<Mutex, HidOut, 8>,
) {
    let started = Instant::now();
    let mut ticker = Ticker::every(Duration::from_millis(20));

    loop {
        let now_ms = started.elapsed().as_millis() as u32;
        state.session.tick(now_ms);

        while let Ok(request) = commands.try_receive() {
            match request {
                Request::PartialLine => state.session.on_host_contact(now_ms),
                Request::Command(command) => {
                    state.session.on_host_contact(now_ms);
                    let (reply, follow_status) = state.handle(command, now_ms);
                    let _ = replies.try_send(reply).ok();
                    if follow_status {
                        // The RP2040 build appends a STATUS line after every
                        // acknowledged command, so the GUI can refresh
                        // without a second round trip; kept identical here.
                        let status = state.status(now_ms);
                        let _ = replies.try_send(status).ok();
                    }
                }
            }
        }

        let should_jiggle = USB_CONFIGURED.load(core::sync::atomic::Ordering::Relaxed)
            && !USB_SUSPENDED.load(core::sync::atomic::Ordering::Relaxed)
            && state.session.should_jiggle(now_ms);
        if should_jiggle && !state.was_jiggling {
            state.engine.on_jiggle_start(now_ms);
        }
        state.was_jiggling = should_jiggle;

        if should_jiggle {
            let testing = state.session.is_testing(now_ms);
            if let Some(action) = state.engine.update(now_ms, testing) {
                let _ = reports
                    .try_send(HidOut {
                        dx: action.dx,
                        dy: action.dy,
                        buttons: action.buttons,
                    })
                    .ok();
            }
        }

        ticker.next().await;
    }
}

#[cfg(target_arch = "arm")]
impl Engine {
    fn status(&self, now_ms: u32) -> Reply {
        let uptime_secs = Instant::now().as_secs() as u32;
        Reply {
            text: common::serialize_response(&common::Response::Status {
                config: *self.engine.config(),
                total_jiggles: self.engine.total_jiggles(),
                uptime_secs,
                paused: self.session.is_paused(now_ms),
                testing: self.session.is_testing(now_ms),
            }),
        }
    }

    /// Returns the reply and whether a STATUS line should follow it.
    fn handle(&mut self, command: common::Command, now_ms: u32) -> (Reply, bool) {
        use common::{Command, JiggleConfig, Response};

        match command {
            Command::GetStatus => (self.status(now_ms), false),
            Command::SetConfig(new_config) => {
                self.engine.set_config(new_config);
                (
                    Reply {
                        text: common::serialize_response(&Response::Ok),
                    },
                    true,
                )
            }
            Command::SaveConfig => {
                let ok = config_store::save(&mut self.flash, self.engine.config());
                let response = if ok {
                    Response::Ok
                } else {
                    Response::Error(common::make_string("flash write failed"))
                };
                (
                    Reply {
                        text: common::serialize_response(&response),
                    },
                    ok,
                )
            }
            Command::ResetDefaults => {
                let defaults = JiggleConfig::default();
                self.engine.set_config(defaults);
                let _ = config_store::save(&mut self.flash, &defaults);
                (
                    Reply {
                        text: common::serialize_response(&Response::Ok),
                    },
                    true,
                )
            }
            Command::StartTest { duration_secs } => {
                self.session.on_test(now_ms, duration_secs);
                self.engine.on_jiggle_start(now_ms);
                (
                    Reply {
                        text: common::serialize_response(&Response::Ok),
                    },
                    true,
                )
            }
            Command::Pause => {
                self.session.on_pause(now_ms);
                (
                    Reply {
                        text: common::serialize_response(&Response::Ok),
                    },
                    true,
                )
            }
            Command::Resume => {
                self.session.on_resume(now_ms);
                (
                    Reply {
                        text: common::serialize_response(&Response::Ok),
                    },
                    true,
                )
            }
        }
    }
}
