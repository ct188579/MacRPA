//! 语音输入：用系统自带的 Speech.framework 做实时的语音转文字。
//!
//! 为什么不在前端用 Web Speech API：打包后的 WKWebView 没有
//! `webkitSpeechRecognition`，点麦克风只会看到"当前环境不支持"。
//! 这里走的是系统听写同一套引擎（SFSpeechRecognizer + AVAudioEngine），
//! 是否需要联网由系统按语言决定。
//!
//! 前端只负责开 / 关，转写结果通过事件推回去：
//! - `speech://partial`：中间结果（整句，覆盖用）
//! - `speech://end`：结束（用户手动停、超时、或识别完成）
//! - `speech://error`：出错，载荷是给人看的错误文案

use std::ptr::NonNull;
use std::sync::Mutex;

use block2::RcBlock;
use objc2::rc::Retained;
use objc2::AllocAnyThread;
use objc2_avf_audio::{AVAudioEngine, AVAudioPCMBuffer, AVAudioTime};
use objc2_foundation::NSError;
use objc2_speech::{
    SFSpeechAudioBufferRecognitionRequest, SFSpeechRecognitionResult, SFSpeechRecognitionTask,
    SFSpeechRecognizer, SFSpeechRecognizerAuthorizationStatus,
};
use tauri::{AppHandle, Emitter};

pub const EV_PARTIAL: &str = "speech://partial";
pub const EV_END: &str = "speech://end";
pub const EV_ERROR: &str = "speech://error";

/// 正在进行的识别会话。引擎、请求、任务三者要一起保活，
/// 任何一个提前释放都会让回调静默失效。
struct Session {
    engine: Retained<AVAudioEngine>,
    request: Retained<SFSpeechAudioBufferRecognitionRequest>,
    task: Retained<SFSpeechRecognitionTask>,
}

// ObjC 对象不是 Send，但这里只会在持有锁的短时间内使用，且所有生命周期
// 都绑在同一个会话上。声明出来是为了能放进 static。
unsafe impl Send for Session {}

static SESSION: Mutex<Option<Session>> = Mutex::new(None);

fn no_permission() -> String {
    "没有语音识别权限，请在「系统设置 → 隐私与安全性 → 语音识别 / 麦克风」里允许 MacRPA".into()
}

/// 用户点开麦克风但没说话就停 / 环境太安静时，系统会回 "No speech detected"。
/// 这不是需要展示给用户的错误，静默结束即可。
fn is_no_speech(msg: &str) -> bool {
    let lower = msg.to_lowercase();
    lower.contains("no speech") || msg.contains("未检测到语音") || msg.contains("没有检测到语音")
}

/// 开始监听。授权弹窗可能异步出现，所以真正的启动逻辑放在回调里。
unsafe fn begin(app: &AppHandle) -> Result<(), String> {
    let recognizer = SFSpeechRecognizer::init(SFSpeechRecognizer::alloc())
        .ok_or_else(|| "系统没有可用的语音识别服务，请先在键盘设置里开启听写".to_string())?;
    if !recognizer.isAvailable() {
        return Err("语音识别服务暂时不可用（可能需要联网，或系统听写未开启）".into());
    }

    let request = SFSpeechAudioBufferRecognitionRequest::new();
    request.setShouldReportPartialResults(true);

    // 识别回调：部分结果实时推给前端
    let app2 = app.clone();
    let result_handler = RcBlock::new(
        move |result: *mut SFSpeechRecognitionResult, error: *mut NSError| {
            if !error.is_null() {
                let msg = unsafe { (*error).localizedDescription() }.to_string();
                if is_no_speech(&msg) {
                    // 没听到人说话：直接当正常结束，不弹提示
                    let _ = app2.emit(EV_END, ());
                    return;
                }
                let _ = app2.emit(EV_ERROR, msg);
                let _ = app2.emit(EV_END, ());
                return;
            }
            if result.is_null() {
                return;
            }
            let r = unsafe { &*result };
            let text = unsafe { r.bestTranscription().formattedString() }.to_string();
            let _ = app2.emit(EV_PARTIAL, text);
            if unsafe { r.isFinal() } {
                let _ = app2.emit(EV_END, ());
            }
        },
    );
    let task = recognizer.recognitionTaskWithRequest_resultHandler(&request, &result_handler);

    // 音频回调：把麦克风缓冲喂给识别器
    let req2 = request.clone();
    let tap = RcBlock::new(
        move |buffer: NonNull<AVAudioPCMBuffer>, _when: NonNull<AVAudioTime>| {
            unsafe { req2.appendAudioPCMBuffer(buffer.as_ref()) };
        },
    );

    let engine = AVAudioEngine::new();
    let input = engine.inputNode();
    let format = input.outputFormatForBus(0);
    input.installTapOnBus_bufferSize_format_block(
        0,
        1024,
        Some(&format),
        RcBlock::as_ptr(&tap) as *mut _,
    );
    engine.prepare();
    if let Err(e) = engine.startAndReturnError() {
        input.removeTapOnBus(0);
        return Err(format!("麦克风启动失败：{}", e.localizedDescription()));
    }

    *SESSION.lock().unwrap() = Some(Session {
        engine,
        request,
        task,
    });
    Ok(())
}

/// 在主线程上真正启动（AVAudioEngine 的搭建和启停放主线程最稳）。
unsafe fn begin_on_main(app: &AppHandle) {
    if let Err(e) = begin(app) {
        let _ = app.emit(EV_ERROR, e);
        let _ = app.emit(EV_END, ());
    }
}

/// 开始语音输入。已在录音时直接返回，前端重复点击不会叠出两条流。
#[tauri::command]
pub fn speech_start(app: AppHandle) -> Result<(), String> {
    if SESSION.lock().unwrap().is_some() {
        return Ok(());
    }

    let handle = app.clone();
    app.run_on_main_thread(move || unsafe {
        let status = SFSpeechRecognizer::authorizationStatus();
        if status == SFSpeechRecognizerAuthorizationStatus::Authorized {
            begin_on_main(&handle);
            return;
        }
        if status != SFSpeechRecognizerAuthorizationStatus::NotDetermined {
            let _ = handle.emit(EV_ERROR, no_permission());
            let _ = handle.emit(EV_END, ());
            return;
        }

        // 还没问过：弹系统授权框，结果回来后再回主线程启动
        let handle2 = handle.clone();
        let handler = RcBlock::new(move |st: SFSpeechRecognizerAuthorizationStatus| {
            let h = handle2.clone();
            let _ = handle2.run_on_main_thread(move || {
                if st == SFSpeechRecognizerAuthorizationStatus::Authorized {
                    begin_on_main(&h);
                } else {
                    let _ = h.emit(EV_ERROR, no_permission());
                    let _ = h.emit(EV_END, ());
                }
            });
        });
        SFSpeechRecognizer::requestAuthorization(&handler);
    })
    .map_err(|e| e.to_string())
}

/// 停止语音输入：先停引擎，再结束请求并取消任务。
#[tauri::command]
pub fn speech_stop(app: AppHandle) -> Result<(), String> {
    app.run_on_main_thread(|| {
        if let Some(s) = SESSION.lock().unwrap().take() {
            unsafe {
                s.engine.stop();
                s.engine.inputNode().removeTapOnBus(0);
                s.request.endAudio();
                s.task.cancel();
            }
        }
    })
    .map_err(|e| e.to_string())
}
