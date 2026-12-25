//! Windows Firewall keeps phones out until there is a rule for this program. Reading the rules is
//! free; adding one needs the person's OK, which Windows asks for itself.

use std::path::PathBuf;

use windows::Win32::Foundation::{CloseHandle, VARIANT_TRUE};
use windows::Win32::NetworkManagement::WindowsFirewall::*;
use windows::Win32::System::Com::{CLSCTX_INPROC_SERVER, CoCreateInstance};
use windows::Win32::System::Threading::{GetExitCodeProcess, INFINITE, WaitForSingleObject};
use windows::Win32::UI::Shell::{SEE_MASK_NOCLOSEPROCESS, SHELLEXECUTEINFOW, ShellExecuteExW};
use windows::Win32::UI::WindowsAndMessaging::SW_HIDE;
use windows::core::{BSTR, HSTRING, PCWSTR, Result, w};

use super::host;

const NAME: &str = "Sidelap app";
/// What the rule was called up to version 0.2. It does the same, so nobody has to allow phones again.
const OLD_NAME: &str = "Control Deck app";
/// Home and public networks. Phone hotspots count as public.
const PROFILES: i32 = 2 | 4;

fn this_program() -> PathBuf {
    std::env::current_exe().unwrap_or_default()
}

fn policy() -> Result<INetFwPolicy2> {
    unsafe { CoCreateInstance(&NetFwPolicy2, None, CLSCTX_INPROC_SERVER) }
}

/// Whether phones on the current network can reach this program.
pub fn lets_phones_in(port: u16) -> Result<bool> {
    unsafe {
        let policy = policy()?;
        let current = policy.CurrentProfileTypes()?;
        let mut on = false;
        for profile in [1, 2, 4].into_iter().filter(|profile| current & profile != 0) {
            on |= policy.get_FirewallEnabled(NET_FW_PROFILE_TYPE2(profile))?.as_bool();
        }
        if !on {
            return Ok(true);
        }
        let rules = policy.Rules()?;
        for name in [NAME, OLD_NAME] {
            if let Ok(rule) = rules.Item(&BSTR::from(name))
                && fits(&rule, port, current)?
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

/// Whether this rule lets phones reach this program on the networks of these kinds.
fn fits(rule: &INetFwRule, port: u16, profiles: i32) -> Result<bool> {
    let text = |text: BSTR| String::from_utf16_lossy(&text);
    unsafe {
        Ok(rule.Enabled()?.as_bool()
            && rule.Action()? == NET_FW_ACTION_ALLOW
            && rule.Profiles()? & profiles == profiles
            && text(rule.LocalPorts()?) == port.to_string()
            && text(rule.ApplicationName()?).eq_ignore_ascii_case(&this_program().to_string_lossy()))
    }
}

/// Only this program, only this port, only devices on the same network.
fn new_rule(port: u16) -> Result<INetFwRule> {
    unsafe {
        let rule: INetFwRule = CoCreateInstance(&NetFwRule, None, CLSCTX_INPROC_SERVER)?;
        rule.SetName(&BSTR::from(NAME))?;
        rule.SetDescription(&BSTR::from("Lets phones on networks you approve reach Sidelap."))?;
        rule.SetApplicationName(&BSTR::from(this_program().to_string_lossy().as_ref()))?;
        rule.SetProtocol(6)?; // TCP
        rule.SetLocalPorts(&BSTR::from(port.to_string()))?;
        rule.SetRemoteAddresses(&BSTR::from("LocalSubnet"))?;
        rule.SetDirection(NET_FW_RULE_DIR_IN)?;
        rule.SetProfiles(PROFILES)?;
        rule.SetAction(NET_FW_ACTION_ALLOW)?;
        rule.SetEnabled(VARIANT_TRUE)?;
        Ok(rule)
    }
}

/// Needs administrator rights.
pub fn add_rule(port: u16) -> Result<()> {
    let (rules, rule) = (unsafe { policy()?.Rules()? }, new_rule(port)?);
    remove_from(&rules);
    unsafe { rules.Add(&rule) }
}

/// Needs administrator rights.
pub fn remove_rule() -> Result<()> {
    remove_from(&unsafe { policy()?.Rules()? });
    Ok(())
}

fn remove_from(rules: &INetFwRules) {
    for name in [NAME, OLD_NAME].map(BSTR::from) {
        // There may be several of the same name; removing only takes one.
        for _ in 0..10 {
            if unsafe { rules.Item(&name).is_err() || rules.Remove(&name).is_err() } {
                break;
            }
        }
    }
}

/// Has Windows ask the person for permission, then adds the rule. Waits for the answer.
pub fn ask(port: u16) -> bool {
    let (program, arguments) = (HSTRING::from(this_program().as_os_str()), HSTRING::from(format!("--allow-phones --port {port}")));
    let mut info = SHELLEXECUTEINFOW {
        cbSize: size_of::<SHELLEXECUTEINFOW>() as u32,
        fMask: SEE_MASK_NOCLOSEPROCESS,
        hwnd: host::find_window(std::process::id()).unwrap_or_default(),
        lpVerb: w!("runas"),
        lpFile: PCWSTR(program.as_ptr()),
        lpParameters: PCWSTR(arguments.as_ptr()),
        nShow: SW_HIDE.0,
        ..Default::default()
    };
    unsafe {
        if ShellExecuteExW(&mut info).is_err() || info.hProcess.is_invalid() {
            return false; // they said no
        }
        WaitForSingleObject(info.hProcess, INFINITE);
        let mut code = 1;
        let answered = GetExitCodeProcess(info.hProcess, &mut code).is_ok();
        let _ = CloseHandle(info.hProcess);
        answered && code == 0
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use windows::Win32::System::Com::{COINIT_APARTMENTTHREADED, CoInitializeEx};

    /// Only builds the rule; adding it is for the person to allow.
    #[test]
    fn the_rule_is_valid_and_recognised() {
        let _ = unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED) };
        let rule = new_rule(8766).unwrap();
        assert!(fits(&rule, 8766, 2).unwrap() && fits(&rule, 8766, 4).unwrap() && fits(&rule, 8766, 6).unwrap());
        assert!(!fits(&rule, 8767, 4).unwrap(), "another port");
        assert!(!fits(&rule, 8766, 1).unwrap(), "a company network");
        assert_eq!(String::from_utf16_lossy(&unsafe { rule.RemoteAddresses() }.unwrap()), "LocalSubnet");
        let start = std::time::Instant::now();
        let answer = lets_phones_in(8766).unwrap();
        println!("phones let in now: {answer}, asked in {:?}", start.elapsed());
    }
}
