//! Spike webrtc-native-interop, browser side. wasm32 drives Chromium's own
//! RTCPeerConnection through web-sys. No Rust WebRTC stack on this target.
#![cfg(target_arch = "wasm32")]

use std::cell::RefCell;
use std::rc::Rc;

use js_sys::{Array, Promise, Reflect, Uint8Array, JSON};
use wasm_bindgen::prelude::*;
use wasm_bindgen::JsCast;
use wasm_bindgen_futures::JsFuture;
use web_sys::{
    MessageEvent, RequestInit, Response, RtcConfiguration, RtcDataChannel, RtcDataChannelInit,
    RtcDataChannelType, RtcIceGatheringState, RtcPeerConnection, RtcSdpType,
    RtcSessionDescriptionInit,
};

fn now() -> f64 {
    web_sys::window().unwrap().performance().unwrap().now()
}

async fn sleep(ms: i32) {
    let p = Promise::new(&mut |res, _| {
        web_sys::window()
            .unwrap()
            .set_timeout_with_callback_and_timeout_and_arguments_0(&res, ms)
            .unwrap();
    });
    let _ = JsFuture::from(p).await;
}

async fn post(path: &str, body: &str) -> Result<String, JsValue> {
    let init = RequestInit::new();
    init.set_method("POST");
    init.set_body(&JsValue::from_str(body));
    let resp: Response = JsFuture::from(
        web_sys::window()
            .unwrap()
            .fetch_with_str_and_init(path, &init),
    )
    .await?
    .dyn_into()?;
    Ok(JsFuture::from(resp.text()?).await?.as_string().unwrap_or_default())
}

async fn log(msg: &str) {
    web_sys::console::log_1(&JsValue::from_str(msg));
    let _ = post("/log", msg).await;
}

fn js_err(e: &JsValue) -> String {
    JSON::stringify(e)
        .ok()
        .and_then(|s| s.as_string())
        .unwrap_or_else(|| format!("{e:?}"))
}

fn mms_of(sdp: &str) -> i64 {
    let key = "a=max-message-size:";
    match sdp.find(key) {
        Some(i) => sdp[i + key.len()..]
            .chars()
            .take_while(|c| c.is_ascii_digit())
            .collect::<String>()
            .parse()
            .unwrap_or(-1),
        None => -1,
    }
}

fn munge(sdp: &str, mms: u32) -> String {
    let key = "a=max-message-size:";
    if let Some(i) = sdp.find(key) {
        let end = sdp[i + key.len()..]
            .find(|c: char| !c.is_ascii_digit())
            .map(|n| i + key.len() + n)
            .unwrap_or(sdp.len());
        format!("{}{mms}{}", &sdp[..i + key.len()], &sdp[end..])
    } else if let Some(i) = sdp.find("a=sctp-port:") {
        format!("{}a=max-message-size:{mms}\r\n{}", &sdp[..i], &sdp[i..])
    } else {
        sdp.to_string()
    }
}

fn query_mms() -> Option<u32> {
    let search = web_sys::window()?.location().search().ok()?;
    for pair in search.trim_start_matches('?').split('&') {
        if let Some(v) = pair.strip_prefix("mms=") {
            return v.parse().ok();
        }
    }
    None
}

struct Inbox {
    texts: Vec<String>,
    bin_lens: Vec<u32>,
    ordered_ok: bool,
    next_seq: u64,
    check_order: bool,
    expect_len: u32,
}

#[wasm_bindgen]
pub async fn run() -> Result<(), JsValue> {
    let report = match bench().await {
        Ok(r) => r,
        Err(e) => format!(r#"{{"error":{}}}"#, js_err(&e)),
    };
    post("/result", &report).await?;
    Ok(())
}

async fn bench() -> Result<String, JsValue> {
    let want = query_mms();
    log(&format!("start mms_query={want:?}")).await;

    let cfg = RtcConfiguration::new();
    cfg.set_ice_servers(&Array::new());
    let pc = RtcPeerConnection::new_with_configuration(&cfg)?;
    let init = RtcDataChannelInit::new();
    init.set_ordered(true);
    let dc = pc.create_data_channel_with_data_channel_dict("mesh", &init);
    dc.set_binary_type(RtcDataChannelType::Arraybuffer);

    let inbox = Rc::new(RefCell::new(Inbox {
        texts: Vec::new(),
        bin_lens: Vec::new(),
        ordered_ok: true,
        next_seq: 0,
        check_order: false,
        expect_len: 0,
    }));
    let ib = inbox.clone();
    let onmsg = Closure::<dyn FnMut(MessageEvent)>::new(move |e: MessageEvent| {
        let mut ib = ib.borrow_mut();
        if let Some(s) = e.data().as_string() {
            ib.texts.push(s);
            return;
        }
        let a = Uint8Array::new(&e.data());
        let len = a.length();
        if ib.check_order && len >= 8 {
            let mut head = [0u8; 8];
            a.subarray(0, 8).copy_to(&mut head);
            let seq = u64::from_le_bytes(head);
            if seq != ib.next_seq || len != ib.expect_len {
                ib.ordered_ok = false;
            }
            ib.next_seq += 1;
        }
        ib.bin_lens.push(len);
    });
    dc.set_onmessage(Some(onmsg.as_ref().unchecked_ref()));
    onmsg.forget();

    let offer = JsFuture::from(pc.create_offer()).await?;
    let mut sdp = Reflect::get(&offer, &"sdp".into())?.as_string().unwrap();
    let offer_raw_mms = mms_of(&sdp);
    if let Some(mms) = want {
        sdp = munge(&sdp, mms);
    }
    let offer_set_mms = mms_of(&sdp);
    let desc = RtcSessionDescriptionInit::new(RtcSdpType::Offer);
    desc.set_sdp(&sdp);
    JsFuture::from(pc.set_local_description(&desc)).await?;
    let t_ice = now();
    while pc.ice_gathering_state() != RtcIceGatheringState::Complete {
        if now() - t_ice > 15000.0 {
            return Err("ice gathering timeout".into());
        }
        sleep(20).await;
    }
    let local = pc.local_description().unwrap();
    let local_sdp = local.sdp();
    let offer_local_mms = mms_of(&local_sdp);
    let body = format!(
        "{{\"type\":\"offer\",\"sdp\":{}}}",
        JSON::stringify(&local_sdp.into())?.as_string().unwrap()
    );
    let ans = post("/offer", &body).await?;
    let ans_v = JSON::parse(&ans)?;
    let mut ans_sdp = Reflect::get(&ans_v, &"sdp".into())?.as_string().unwrap();
    let answer_raw_mms = mms_of(&ans_sdp);
    if let Some(mms) = want {
        ans_sdp = munge(&ans_sdp, mms);
    }
    let answer_set_mms = mms_of(&ans_sdp);
    let adesc = RtcSessionDescriptionInit::new(RtcSdpType::Answer);
    adesc.set_sdp(&ans_sdp);
    JsFuture::from(pc.set_remote_description(&adesc)).await?;

    let t0 = now();
    while dc.ready_state() != web_sys::RtcDataChannelState::Open {
        if now() - t0 > 15000.0 {
            return Err("channel did not open".into());
        }
        sleep(10).await;
    }
    let open_ms = now() - t0;
    let sctp = Reflect::get(&pc, &"sctp".into())?;
    let max_msg = Reflect::get(&sctp, &"maxMessageSize".into())?
        .as_f64()
        .unwrap_or(-1.0);
    log(&format!(
        "open {open_ms:.0} ms browser_maxMessageSize={max_msg} offer_raw={offer_raw_mms} offer_local={offer_local_mms} answer_raw={answer_raw_mms} answer_set={answer_set_mms}"
    ))
    .await;

    dc.send_with_str("ping")?;
    let pong = wait_text(&inbox, |s| s == "pong", 5000.0).await?;
    let _ = pong;

    let mut probes = vec![16384u32, 65536, 131072, 262112, 262143, 262144];
    if want.unwrap_or(0) > 262144 {
        probes.extend([300_000, 524_288, 1_048_576]);
    }
    let mut probe_json = Vec::new();
    let mut largest_both = 0u32;
    for size in probes {
        let row = probe_both(&dc, &inbox, size).await?;
        log(&row).await;
        let both = row.contains("\"down\":\"ok\"") && row.contains("\"up\":\"ok\"");
        if both {
            largest_both = size;
        }
        probe_json.push(row);
        if !dc_open(&dc) {
            log("channel closed during probe").await;
            break;
        }
    }

    let piece = if largest_both > 0 { largest_both } else { 16384 };
    let total = 64 * 1024 * 1024u32;
    let n = (total / piece).max(8);
    log(&format!("bulk piece={piece} n={n}")).await;
    let down = bulk_down(&dc, &inbox, n, piece).await?;
    log(&format!("down {down}")).await;
    let up = if dc_open(&dc) {
        bulk_up(&dc, &inbox, n, piece).await?
    } else {
        r#"{"error":"channel closed before up"}"#.to_string()
    };
    log(&format!("up {up}")).await;

    // One step past the negotiated size, after the throughput sample, so a
    // close here does not erase the measurement.
    let mut over = String::new();
    if dc_open(&dc) {
        let over_size = (max_msg as u32).saturating_add(1).max(262145);
        over = probe_both(&dc, &inbox, over_size).await.unwrap_or_else(|e| {
            format!(r#"{{"size":{over_size},"error":{}}}"#, js_err(&e))
        });
        log(&format!("over {over}")).await;
    }

    Ok(format!(
        r#"{{"open_ms":{open_ms:.0},"browser_maxMessageSize":{max_msg},"offer_raw_mms":{offer_raw_mms},"offer_set_mms":{offer_set_mms},"offer_local_mms":{offer_local_mms},"answer_raw_mms":{answer_raw_mms},"answer_set_mms":{answer_set_mms},"probes":[{}],"largest_both":{largest_both},"bulk_piece":{piece},"bulk_n":{n},"down":{down},"up":{up},"oversize":{}}}"#,
        probe_json.join(","),
        if over.is_empty() { "null".into() } else { over },
    ))
}

fn dc_open(dc: &RtcDataChannel) -> bool {
    dc.ready_state() == web_sys::RtcDataChannelState::Open
}

async fn probe_both(dc: &RtcDataChannel, inbox: &Rc<RefCell<Inbox>>, size: u32) -> Result<String, JsValue> {
    let down = probe_down(dc, inbox, size).await?;
    let up = if dc_open(dc) {
        probe_up(dc, inbox, size).await?
    } else {
        r#""channel-closed""#.into()
    };
    Ok(format!(r#"{{"size":{size},"down":{down},"up":{up}}}"#))
}

async fn probe_down(dc: &RtcDataChannel, inbox: &Rc<RefCell<Inbox>>, size: u32) -> Result<String, JsValue> {
    let bin_at = inbox.borrow().bin_lens.len();
    let text_at = inbox.borrow().texts.len();
    dc.send_with_str(&format!("probe-down {size}"))?;
    let t = now();
    let reply = loop {
        if let Some(s) = inbox.borrow().texts[text_at..]
            .iter()
            .find(|s| s.starts_with(&format!("probe-down {size} ")))
            .cloned()
        {
            break s;
        }
        if now() - t > 8000.0 {
            return Ok(r#""timeout""#.into());
        }
        sleep(5).await;
    };
    let got = inbox.borrow().bin_lens[bin_at..]
        .iter()
        .any(|n| *n == size);
    let status = reply.split_whitespace().nth(2).unwrap_or("?");
    if status == "ok" && got {
        Ok(r#""ok""#.into())
    } else if status == "ok" && !got {
        Ok(r#""ack-without-bytes""#.into())
    } else {
        Ok(format!("\"{status}\""))
    }
}

async fn probe_up(dc: &RtcDataChannel, inbox: &Rc<RefCell<Inbox>>, size: u32) -> Result<String, JsValue> {
    let text_at = inbox.borrow().texts.len();
    dc.send_with_str(&format!("probe-up {size}"))?;
    let mut buf = vec![0x5Au8; size as usize];
    buf[..8].copy_from_slice(&0u64.to_le_bytes());
    if let Err(e) = dc.send_with_u8_array(&buf) {
        let _ = dc.send_with_str(&format!("probe-up-abort {size}"));
        let err = js_err(&e).replace('"', "'");
        // Still wait briefly so the abort reply does not collide with the next probe.
        let _ = wait_text_from(inbox, text_at, |s| s.starts_with(&format!("probe-up {size} ")), 3000.0).await;
        return Ok(format!("\"send-threw {err}\""));
    }
    let reply = match wait_text_from(inbox, text_at, |s| s.starts_with(&format!("probe-up {size} ")), 8000.0).await {
        Ok(s) => s,
        Err(_) => return Ok(r#""timeout""#.into()),
    };
    let status = reply.split_whitespace().nth(2).unwrap_or("?");
    Ok(format!("\"{status}\""))
}

async fn bulk_down(dc: &RtcDataChannel, inbox: &Rc<RefCell<Inbox>>, n: u32, size: u32) -> Result<String, JsValue> {
    {
        let mut ib = inbox.borrow_mut();
        ib.check_order = true;
        ib.ordered_ok = true;
        ib.next_seq = 0;
        ib.expect_len = size;
        ib.bin_lens.clear();
    }
    let t = now();
    dc.send_with_str(&format!("bulk-down {n} {size}"))?;
    let text_at = inbox.borrow().texts.len();
    loop {
        let (count, done, ordered) = {
            let ib = inbox.borrow();
            let done = ib.texts[text_at..]
                .iter()
                .any(|s| s.starts_with("bulk-down-done") || s.starts_with("bulk-down-fail"));
            (ib.bin_lens.len(), done, ib.ordered_ok)
        };
        if done && count as u32 >= n {
            let ms = now() - t;
            let bytes = n as f64 * size as f64;
            let mib = bytes / 1048576.0 / (ms / 1000.0);
            return Ok(format!(
                r#"{{"msgs":{n},"bytes":{bytes},"ordered_complete":{ordered},"ms":{ms:.0},"MiB_s":{mib:.2}}}"#
            ));
        }
        if now() - t > 120000.0 {
            return Ok(format!(
                r#"{{"error":"timeout","msgs":{count},"ordered_complete":{ordered}}}"#
            ));
        }
        sleep(5).await;
    }
}

async fn bulk_up(dc: &RtcDataChannel, inbox: &Rc<RefCell<Inbox>>, n: u32, size: u32) -> Result<String, JsValue> {
    let text_at = inbox.borrow().texts.len();
    dc.send_with_str(&format!("bulk-up {n} {size}"))?;
    let mut buf = vec![0x5Au8; size as usize];
    let t = now();
    let mut i = 0u32;
    while i < n {
        if !dc_open(dc) {
            return Ok(r#"{"error":"channel closed"}"#.into());
        }
        let mut spun = 0;
        while i < n && dc.buffered_amount() < (4 << 20) && spun < 8 {
            buf[..8].copy_from_slice(&(i as u64).to_le_bytes());
            if let Err(e) = dc.send_with_u8_array(&buf) {
                return Ok(format!(r#"{{"error":"send {}"}}"#, js_err(&e).replace('"', "'")));
            }
            i += 1;
            spun += 1;
        }
        sleep(1).await;
        if now() - t > 120000.0 {
            return Ok(format!(r#"{{"error":"timeout","sent":{i}}}"#));
        }
    }
    let reply = match wait_text_from(inbox, text_at, |s| s.starts_with("bulk-up "), 120000.0).await {
        Ok(s) => s,
        Err(_) => return Ok(format!(r#"{{"error":"reply timeout","sent":{i}}}"#)),
    };
    let w: Vec<&str> = reply.split_whitespace().collect();
    // bulk-up <ms> <ok> <bytes>
    let native_ms: f64 = w.get(1).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let ok = w.get(2).copied().unwrap_or("false");
    let bytes: f64 = w.get(3).and_then(|s| s.parse().ok()).unwrap_or(0.0);
    let ms = if native_ms > 0.0 { native_ms } else { now() - t };
    let mib = bytes / 1048576.0 / (ms / 1000.0);
    let browser_ms = now() - t;
    Ok(format!(
        r#"{{"msgs":{n},"bytes":{bytes},"ordered_complete":{ok},"native_ms":{native_ms:.0},"browser_ms":{browser_ms:.0},"MiB_s":{mib:.2}}}"#
    ))
}

async fn wait_text(inbox: &Rc<RefCell<Inbox>>, pred: impl Fn(&str) -> bool, ms: f64) -> Result<String, JsValue> {
    wait_text_from(inbox, 0, pred, ms).await
}

async fn wait_text_from(
    inbox: &Rc<RefCell<Inbox>>,
    from: usize,
    pred: impl Fn(&str) -> bool,
    ms: f64,
) -> Result<String, JsValue> {
    let t = now();
    loop {
        if let Some(s) = inbox.borrow().texts[from..].iter().find(|s| pred(s)).cloned() {
            return Ok(s);
        }
        if now() - t > ms {
            return Err("timeout".into());
        }
        sleep(5).await;
    }
}
