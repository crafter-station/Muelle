//! Display brightness read/write via WMI COM (`root\WMI`, internal laptop
//! displays) with zero subprocess spawning. Must be called from a worker
//! thread with COM initialized.

use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, CoCreateInstance, CoSetProxyBlanket, EOAC_NONE, RPC_C_AUTHN_LEVEL_CALL,
    RPC_C_IMP_LEVEL_IMPERSONATE,
};
use windows::Win32::System::Variant::{VARIANT, VT_I4, VT_UI1, VT_UI4};
use windows::Win32::System::Wmi::{
    IWbemClassObject, IWbemLocator, IWbemServices, WBEM_FLAG_FORWARD_ONLY,
    WBEM_FLAG_RETURN_IMMEDIATELY, WBEM_INFINITE, WbemLocator,
};
use windows::core::{BSTR, w};

const RPC_C_AUTHN_WINNT: u32 = 10;
const RPC_C_AUTHZ_NONE: u32 = 0;

fn connect_wmi() -> Option<IWbemServices> {
    // SAFETY: Caller has COM initialized on this worker thread.
    unsafe {
        let locator: IWbemLocator =
            CoCreateInstance(&WbemLocator, None, CLSCTX_INPROC_SERVER).ok()?;
        let services = locator
            .ConnectServer(
                &BSTR::from(r"ROOT\WMI"),
                &BSTR::new(),
                &BSTR::new(),
                &BSTR::new(),
                0,
                &BSTR::new(),
                None,
            )
            .ok()?;
        // Ignore RPC_E_TOO_LATE when security is already initialized for the process.
        let _ = CoSetProxyBlanket(
            &services,
            RPC_C_AUTHN_WINNT,
            RPC_C_AUTHZ_NONE,
            None,
            RPC_C_AUTHN_LEVEL_CALL,
            RPC_C_IMP_LEVEL_IMPERSONATE,
            None,
            EOAC_NONE,
        );
        Some(services)
    }
}

fn variant_to_u8(val: &VARIANT) -> Option<u8> {
    // SAFETY: Inspects variant tag before reading the corresponding union field.
    unsafe {
        let inner = &val.Anonymous.Anonymous;
        match inner.vt {
            VT_UI1 => Some(inner.Anonymous.bVal.min(100)),
            VT_UI4 => Some((inner.Anonymous.ulVal as u8).min(100)),
            VT_I4 => Some(inner.Anonymous.lVal.clamp(0, 100) as u8),
            _ => None,
        }
    }
}

/// Returns the primary internal display's brightness (0..=100), or `None` when
/// no WMI-controllable panel is present (e.g. desktop external monitor only).
#[must_use]
pub fn get() -> Option<u8> {
    let services = connect_wmi()?;
    // SAFETY: Standard WQL query and forward-only enum; all COM refs dropped cleanly.
    unsafe {
        let enumerator = services
            .ExecQuery(
                &BSTR::from("WQL"),
                &BSTR::from("SELECT CurrentBrightness FROM WmiMonitorBrightness"),
                WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
                None,
            )
            .ok()?;
        let mut objs: [Option<IWbemClassObject>; 1] = [None];
        let mut returned = 0u32;
        if enumerator
            .Next(WBEM_INFINITE, &mut objs, &raw mut returned)
            .is_err()
            || returned == 0
        {
            return None;
        }
        let obj = objs[0].as_ref()?;
        let mut val = VARIANT::default();
        obj.Get(w!("CurrentBrightness"), 0, &mut val, None, None)
            .ok()?;
        variant_to_u8(&val)
    }
}

/// Sets the primary internal display's brightness (0..=100).
pub fn set(percent: u8) -> bool {
    let Some(services) = connect_wmi() else {
        return false;
    };
    let target = percent.min(100);
    // SAFETY: Standard WMI method invocation (`WmiMonitorBrightnessMethods::WmiSetBrightness`).
    unsafe {
        let Ok(enumerator) = services.ExecQuery(
            &BSTR::from("WQL"),
            &BSTR::from("SELECT __RELPATH FROM WmiMonitorBrightnessMethods"),
            WBEM_FLAG_FORWARD_ONLY | WBEM_FLAG_RETURN_IMMEDIATELY,
            None,
        ) else {
            return false;
        };
        let mut objs: [Option<IWbemClassObject>; 1] = [None];
        let mut returned = 0u32;
        if enumerator
            .Next(WBEM_INFINITE, &mut objs, &raw mut returned)
            .is_err()
            || returned == 0
        {
            return false;
        }
        let Some(obj) = objs[0].as_ref() else {
            return false;
        };
        let mut relpath_var = VARIANT::default();
        if obj
            .Get(w!("__RELPATH"), 0, &mut relpath_var, None, None)
            .is_err()
        {
            return false;
        }
        let path_bstr = relpath_var.Anonymous.Anonymous.Anonymous.bstrVal.clone();

        let mut class_obj: Option<IWbemClassObject> = None;
        if services
            .GetObject(
                &BSTR::from("WmiMonitorBrightnessMethods"),
                Default::default(),
                None,
                Some(&mut class_obj),
                None,
            )
            .is_err()
        {
            return false;
        }
        let Some(class_obj) = class_obj else {
            return false;
        };
        let mut in_sig: Option<IWbemClassObject> = None;
        if class_obj
            .GetMethod(w!("WmiSetBrightness"), 0, &mut in_sig, std::ptr::null_mut())
            .is_err()
        {
            return false;
        }
        let Some(in_sig) = in_sig else {
            return false;
        };
        let Ok(in_params) = in_sig.SpawnInstance(0) else {
            return false;
        };

        let brightness_var = VARIANT::from(target);
        let timeout_var = VARIANT::from(1u32);
        if in_params
            .Put(w!("Brightness"), 0, &brightness_var, 0)
            .is_err()
            || in_params.Put(w!("Timeout"), 0, &timeout_var, 0).is_err()
        {
            return false;
        }

        services
            .ExecMethod(
                &path_bstr,
                &BSTR::from("WmiSetBrightness"),
                Default::default(),
                None,
                &in_params,
                None,
                None,
            )
            .is_ok()
    }
}
