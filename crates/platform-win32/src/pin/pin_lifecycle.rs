use super::*;
/// Run outside the native pin message loop. Persistence failure leaves the window open.
pub fn close_sync(app: &PinContext, id: &str, destroy: bool) -> Result<(), String> {
    app.wait_ready(id)?;
    {
        let mut rt = app.pin_runtime.lock().map_err(|_| "贴图状态锁损坏")?;
        if !rt.closing.insert(id.into()) {
            return Err("贴图正在关闭".into());
        }
    }
    let result = close_inner(app, id, destroy);
    if let Ok(mut rt) = app.pin_runtime.lock() {
        rt.closing.remove(id);
    }
    result
}

fn close_inner(app: &PinContext, id: &str, destroy: bool) -> Result<(), String> {
    native_pin::set_enabled(id, false)?;
    let result = if destroy {
        app.persistence
            .lock()
            .map_err(|_| "贴图保存锁损坏".to_string())
            .and_then(|_guard| app.repository.remove(id))
    } else {
        app.persist_one(id, true)
    };
    if let Err(error) = result {
        if let Err(error) = native_pin::set_enabled(id, true) {
            app.events.report("pin", error);
        }
        return Err(format!("贴图未关闭，保存失败：{error}"));
    }
    if let Err(error) = native_pin::destroy(id) {
        if let Err(enable_error) = native_pin::set_enabled(id, true) {
            app.events.report("pin", enable_error);
        }
        return Err(format!("已保存贴图，但关闭窗口失败，请重试：{error}"));
    }
    app.pin_runtime
        .lock()
        .map_err(|_| "贴图状态锁损坏")?
        .remove(id);
    app.events
        .send(AppEvent::PinAction(PinEvent::Closed { pin_id: id.into() }));
    Ok(())
}
pub async fn close(app: PinContext, id: String) -> Result<(), String> {
    close_sync(&app, &id, false)
}
pub async fn destroy_permanently(app: PinContext, id: String) -> Result<(), String> {
    close_sync(&app, &id, true)
}
