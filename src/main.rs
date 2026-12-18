mod transaction;

use serde::{Deserialize, Serialize};
use std::{
    collections::BTreeMap,
    env, fs,
    io::{self, Write},
    path::PathBuf,
};
use windows::{
    Win32::{
        Devices::FunctionDiscovery::PKEY_Device_FriendlyName,
        Media::Audio::{
            DEVICE_STATE_ACTIVE, EDataFlow, ERole, IMMDeviceEnumerator, MMDeviceEnumerator,
            eCapture, eCommunications, eConsole, eMultimedia, eRender,
        },
        System::Com::{
            CLSCTX_ALL, CLSCTX_INPROC_SERVER, COINIT_APARTMENTTHREADED, CoCreateInstance,
            CoInitializeEx, CoTaskMemFree, CoUninitialize, STGM_READ,
            StructuredStorage::{PropVariantClear, PropVariantToStringAlloc},
        },
    },
    core::{GUID, HRESULT, IUnknown, Interface, PCWSTR},
};
type Err = Box<dyn std::error::Error>;
type Result<T> = std::result::Result<T, Err>;

#[repr(transparent)]
#[derive(Clone, PartialEq, Eq)]
struct WindowsPolicy(IUnknown);
#[repr(C)]
struct PolicyVtbl {
    base: windows::core::IUnknown_Vtbl,
    // The Windows 10/11 IPolicyConfig slots preceding SetDefaultEndpoint.
    _other_methods: [usize; 10],
    set_default: unsafe extern "system" fn(*mut std::ffi::c_void, PCWSTR, ERole) -> HRESULT,
}
unsafe impl Interface for WindowsPolicy {
    type Vtable = PolicyVtbl;
    const IID: GUID = GUID::from_u128(0xf8679f50_850a_41cf_9c72_430f290290c8);
}
const POLICY_CLASS: GUID = GUID::from_u128(0x870af99c_171d_4f9e_af0d_e63df40c2bc9);
const ROLES: [ERole; 3] = [eConsole, eMultimedia, eCommunications];
struct Com;
impl Com {
    fn init() -> Result<Self> {
        unsafe { CoInitializeEx(None, COINIT_APARTMENTTHREADED).ok()? };
        Ok(Self)
    }
}
impl Drop for Com {
    fn drop(&mut self) {
        unsafe { CoUninitialize() }
    }
}
#[derive(Clone, Debug)]
struct Endpoint {
    id: String,
    name: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
struct Profile {
    output: String,
    input: String,
}

fn path() -> Result<PathBuf> {
    Ok(
        PathBuf::from(env::var_os("LOCALAPPDATA").ok_or("LOCALAPPDATA introuvable")?)
            .join("Audio-Profils")
            .join("profiles.json"),
    )
}
fn profiles_at(path: &std::path::Path) -> Result<BTreeMap<String, Profile>> {
    match fs::read(path) {
        Ok(data) => Ok(serde_json::from_slice(&data)?),
        Err(e) if e.kind() == io::ErrorKind::NotFound => Ok(BTreeMap::new()),
        Err(e) => Err(e.into()),
    }
}
fn profiles() -> Result<BTreeMap<String, Profile>> {
    profiles_at(&path()?)
}
fn profile_lock(path: &std::path::Path) -> Result<fs::File> {
    fs::create_dir_all(
        path.parent()
            .ok_or("Dossier de configuration introuvable")?,
    )?;
    let lock = fs::OpenOptions::new()
        .read(true)
        .write(true)
        .create(true)
        .truncate(false)
        .open(path.with_extension("lock"))?;
    lock.lock()?;
    Ok(lock)
}
fn insert_profile(path: &std::path::Path, name: String, profile: Profile) -> Result<()> {
    let _lock = profile_lock(path)?;
    let mut data = profiles_at(path)?;
    if !valid_name(&name) || data.contains_key(&name) {
        return Err("Nom invalide ou déjà utilisé".into());
    }
    data.insert(name, profile);
    store_at(path, &data)
}
fn store_at(path: &std::path::Path, data: &BTreeMap<String, Profile>) -> Result<()> {
    fs::create_dir_all(
        path.parent()
            .ok_or("Dossier de configuration introuvable")?,
    )?;
    let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
    fs::write(&tmp, serde_json::to_vec_pretty(data)?)?;
    if let Err(e) = fs::rename(&tmp, path) {
        let _ = fs::remove_file(tmp);
        return Err(e.into());
    }
    Ok(())
}
fn endpoint_id(dev: &windows::Win32::Media::Audio::IMMDevice) -> Result<String> {
    unsafe {
        let id = dev.GetId()?;
        let text = id.to_string();
        CoTaskMemFree(Some(id.0.cast()));
        Ok(text?)
    }
}
fn endpoints(devices: &IMMDeviceEnumerator, flow: EDataFlow) -> Result<Vec<Endpoint>> {
    unsafe {
        let list = devices.EnumAudioEndpoints(flow, DEVICE_STATE_ACTIVE)?;
        let mut out = Vec::new();
        for index in 0..list.GetCount()? {
            let dev = list.Item(index)?;
            let id = endpoint_id(&dev)?;
            let name = (|| -> windows::core::Result<String> {
                let store = dev.OpenPropertyStore(STGM_READ)?;
                let mut value = store.GetValue(&PKEY_Device_FriendlyName)?;
                let ptr = PropVariantToStringAlloc(&value);
                let _ = PropVariantClear(&mut value);
                let ptr = ptr?;
                let name = ptr.to_string();
                CoTaskMemFree(Some(ptr.0.cast()));
                Ok(name?)
            })()
            .unwrap_or_else(|_| id.clone());
            out.push(Endpoint { id, name });
        }
        out.sort_by(|a, b| a.name.cmp(&b.name).then(a.id.cmp(&b.id)));
        Ok(out)
    }
}
fn choose(items: &[Endpoint], id: &str) -> Result<Endpoint> {
    items
        .iter()
        .find(|e| e.id == id)
        .cloned()
        .ok_or("Le périphérique du profil n’est pas connecté. Rien n’a été changé.".into())
}
fn set(policy: &WindowsPolicy, id: &str, role: ERole) -> Result<()> {
    let wide = id.encode_utf16().chain([0]).collect::<Vec<_>>();
    unsafe { (policy.vtable().set_default)(policy.as_raw(), PCWSTR(wide.as_ptr()), role).ok()? };
    Ok(())
}
fn current(devices: &IMMDeviceEnumerator, flow: EDataFlow, role: ERole) -> Result<String> {
    endpoint_id(&unsafe { devices.GetDefaultAudioEndpoint(flow, role)? })
}
fn route_label(flow: EDataFlow, role: ERole) -> String {
    let dir = if flow == eRender { "sortie" } else { "entrée" };
    let usage = if role == eConsole {
        "général"
    } else if role == eMultimedia {
        "multimédia"
    } else {
        "communications"
    };
    format!("{dir} / {usage}")
}
fn routes(
    devices: &IMMDeviceEnumerator,
    output: &Endpoint,
    input: &Endpoint,
) -> Result<Vec<transaction::Change<(EDataFlow, ERole)>>> {
    let mut entries = Vec::new();
    for (flow, id) in [(eRender, &output.id), (eCapture, &input.id)] {
        for role in ROLES {
            entries.push(transaction::Change {
                key: (flow, role),
                from: current(devices, flow, role)?,
                to: id.clone(),
            });
        }
    }
    Ok(entries)
}
fn apply(devices: &IMMDeviceEnumerator, output: &Endpoint, input: &Endpoint) -> Result<()> {
    let _lock = profile_lock(&path()?)?;
    let changes: Vec<_> = routes(devices, output, input)?
        .into_iter()
        .filter(|c| c.from != c.to)
        .collect();
    if changes.is_empty() {
        return Ok(());
    }
    let policy: WindowsPolicy = unsafe { CoCreateInstance(&POLICY_CLASS, None, CLSCTX_ALL)? };
    transaction::apply(
        &changes,
        |(flow, role)| current(devices, flow, role),
        |(_, role), id| set(&policy, id, role),
        |(flow, role)| route_label(flow, role),
    )
}
fn print_devices(label: &str, items: &[Endpoint]) {
    println!("{label} :");
    for (i, item) in items.iter().enumerate() {
        println!("  {}. {}", i + 1, item.name)
    }
}
fn line(prompt: &str) -> Result<String> {
    print!("{prompt} ");
    io::stdout().flush()?;
    let mut value = String::new();
    if io::stdin().read_line(&mut value)? == 0 {
        return Err("Saisie terminée".into());
    }
    Ok(value.trim().to_owned())
}
fn index(items: &[Endpoint], value: &str) -> Result<String> {
    let number: usize = value.parse()?;
    let i = number.checked_sub(1).ok_or("Numéro inconnu")?;
    Ok(items.get(i).ok_or("Numéro inconnu")?.id.clone())
}
fn valid_name(name: &str) -> bool {
    !name.is_empty() && name.len() <= 80 && !name.chars().any(char::is_control)
}
fn run() -> Result<()> {
    let args: Vec<String> = env::args().skip(1).collect();
    if matches!(args.first().map(String::as_str), Some("--help" | "-h")) {
        println!(
            "audio-profils [devices | profiles | apply NOM | preview NOM]\nSans argument : menu interactif."
        );
        return Ok(());
    }
    let _com = Com::init()?;
    let devices: IMMDeviceEnumerator =
        unsafe { CoCreateInstance(&MMDeviceEnumerator, None, CLSCTX_INPROC_SERVER)? };
    let outputs = endpoints(&devices, eRender)?;
    let inputs = endpoints(&devices, eCapture)?;
    let data = profiles()?;
    let show = || {
        print_devices("Sorties", &outputs);
        print_devices("Entrées", &inputs);
    };
    let use_profile = |name: &str, data: &BTreeMap<String, Profile>, write: bool| -> Result<()> {
        let profile = data.get(name).ok_or("Profil introuvable")?;
        let output = choose(&outputs, &profile.output)?;
        let input = choose(&inputs, &profile.input)?;
        if write {
            apply(&devices, &output, &input)?;
        } else {
            for change in routes(&devices, &output, &input)? {
                let (flow, role) = change.key;
                let (items, target) = if flow == eRender {
                    (&outputs, &output)
                } else {
                    (&inputs, &input)
                };
                let old = items
                    .iter()
                    .find(|item| item.id == change.from)
                    .map_or("périphérique non listé", |item| item.name.as_str());
                println!(
                    "{} : {} -> {} ({})",
                    route_label(flow, role),
                    old,
                    target.name,
                    if change.from == change.to {
                        "inchangé"
                    } else {
                        "à modifier"
                    }
                );
            }
        }
        println!(
            "{} : sortie = {} ; entrée = {}",
            if write { "Appliqué" } else { "Aperçu" },
            output.name,
            input.name
        );
        Ok(())
    };
    match args.as_slice() {
        [] => {
            println!("Audio Profils");
            for (i, name) in data.keys().enumerate() {
                println!("{}. {name}", i + 1)
            }
            println!("n. Nouveau profil   q. Quitter");
            match line("Choix :")?.as_str() {
                "q" | "" => {}
                "n" => {
                    let name = line("Nom :")?;
                    if !valid_name(&name) || data.contains_key(&name) {
                        return Err("Nom invalide ou déjà utilisé".into());
                    }
                    show();
                    let output = index(&outputs, &line("Numéro de sortie :")?)?;
                    let input = index(&inputs, &line("Numéro d’entrée :")?)?;
                    insert_profile(&path()?, name, Profile { output, input })?;
                    println!("Profil enregistré. Les périphériques n’ont pas été modifiés.");
                }
                value => {
                    let num: usize = value.parse()?;
                    let name = data
                        .keys()
                        .nth(num.checked_sub(1).ok_or("Numéro inconnu")?)
                        .ok_or("Numéro inconnu")?;
                    use_profile(name, &data, true)?;
                }
            }
        }
        [cmd] if cmd == "devices" => show(),
        [cmd] if cmd == "profiles" => {
            for name in data.keys() {
                println!("{name}")
            }
        }
        [cmd, name] if cmd == "apply" || cmd == "preview" => {
            use_profile(name, &data, cmd == "apply")?
        }
        _ => return Err("Arguments inconnus. Utilise --help.".into()),
    }
    Ok(())
}
fn main() {
    if let Err(e) = run() {
        eprintln!("{e}");
        std::process::exit(1);
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn exact_ids_and_selection() {
        let a = Endpoint {
            id: "123".into(),
            name: "Monitor".into(),
        };
        let b = Endpoint {
            id: "456".into(),
            name: "Monitor".into(),
        };
        assert_eq!(choose(&[a.clone(), b.clone()], "456").unwrap().id, "456");
        assert!(choose(std::slice::from_ref(&a), "12").is_err());
        assert_eq!(index(&[a, b], "1").unwrap(), "123");
        assert!(index(&[], "0").is_err());
    }
    #[test]
    fn profile_roundtrip_and_names() {
        let p = Profile {
            output: "one".into(),
            input: "two".into(),
        };
        assert_eq!(
            p,
            serde_json::from_str(&serde_json::to_string(&p).unwrap()).unwrap()
        );
        assert!(!valid_name(""));
        assert!(!valid_name("One\nTwo"));
        assert!(valid_name("Écran"));
    }

    #[test]
    fn concurrent_creations_do_not_overwrite_each_other() {
        let dir = env::temp_dir().join(format!(
            "audio-profiles-test-{}-{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        fs::create_dir(&dir).unwrap();
        let path = dir.join("profiles.json");
        std::thread::scope(|scope| {
            for name in ["Écran", "Casque"] {
                let path = &path;
                scope.spawn(move || {
                    insert_profile(
                        path,
                        name.into(),
                        Profile {
                            output: "out".into(),
                            input: "in".into(),
                        },
                    )
                    .unwrap()
                });
            }
        });
        assert_eq!(profiles_at(&path).unwrap().len(), 2);
        // Simulate an unavailable staging path; the committed JSON must survive.
        let tmp = path.with_extension(format!("{}.tmp", std::process::id()));
        fs::create_dir(&tmp).unwrap();
        assert!(
            insert_profile(
                &path,
                "Autre".into(),
                Profile {
                    output: "one".into(),
                    input: "two".into()
                }
            )
            .is_err()
        );
        assert_eq!(profiles_at(&path).unwrap().len(), 2);
        fs::remove_dir(&tmp).unwrap();
        fs::remove_file(&path).unwrap();
        fs::remove_file(path.with_extension("lock")).unwrap();
        fs::remove_dir(&dir).unwrap();
    }
}
