fn main() {
    let pre = macrpa_platform::permission::screen_preflight();
    let granted = macrpa_platform::permission::screen_recording_granted();
    let d = macrpa_platform::permission::diagnose();
    println!("preflight       = {}", pre);
    println!("granted(合成)   = {}", granted);
    println!("probe           = {}", d.screen_probe);
    println!("accessibility   = {} (api={} probe={})", d.accessibility, d.ax_api, d.ax_probe);
    println!("automation      = {} / {}", d.automation_state, d.automation_label);
    println!("signature       = {}  cdhash={}", d.signature, d.cdhash);
    println!("--- hint ---\n{}", d.hint);
}
