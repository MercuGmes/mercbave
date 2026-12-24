use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::ptr::{null, null_mut};

use windows_sys::Win32::Foundation::*;
use windows_sys::Win32::Security::Authorization::*;
use windows_sys::Win32::Security::Isolation::*;
use windows_sys::Win32::Security::*;
use windows_sys::Win32::System::JobObjects::*;
use windows_sys::Win32::System::Threading::*;

const PROFILE: &str = "MercBave.Contenido";

/// Mitigaciones que Windows aplica antes de que el hijo ejecute nada
/// (valores `PROCESS_CREATION_MITIGATION_POLICY_*` de winnt.h).
const MITIGATIONS: u64 = (1 << 24) // fallar ante un handle inválido
    | (1 << 32) // sin DLL de extensión inyectadas
    | (1 << 48) // solo fuentes del sistema
    | (1 << 52) // sin DLL remotas
    | (1 << 56) // sin DLL de baja integridad
    | (1 << 60); // preferir System32

/// Variables que el proceso aislado necesita. El resto (que puede incluir claves
/// o rutas del usuario) no se le entrega.
const ENVIRONMENT: &[&str] = &[
    "ALLUSERSPROFILE", "APPDATA", "COMPUTERNAME", "COMSPEC", "HOMEDRIVE", "HOMEPATH", "LOCALAPPDATA",
    "NUMBER_OF_PROCESSORS", "OS", "PROCESSOR_ARCHITECTURE", "PROCESSOR_IDENTIFIER", "PROGRAMDATA",
    "PROGRAMFILES", "PROGRAMFILES(X86)", "RUST_BACKTRACE", "RUST_LOG", "SYSTEMDRIVE", "SYSTEMROOT", "TEMP",
    "TMP", "USERPROFILE", "WINDIR", "IPC_CHANNEL_WIN_DEBUG_TRACE", "MERCBAVE_SANDBOX_LOG",
];

fn wide(s: impl AsRef<OsStr>) -> Vec<u16> {
    s.as_ref().encode_wide().chain([0]).collect()
}

fn last_error(what: &str) -> String {
    format!("{what}: {}", std::io::Error::last_os_error())
}

/// Crea (o reutiliza) el contenedor, deja que lea este ejecutable y comprueba
/// que se puede arrancar dentro. Devuelve el SID en texto.
pub fn prepare() -> Result<String, String> {
    let name = wide(PROFILE);
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let (sid_text, first_time) = unsafe {
        let mut sid: PSID = null_mut();
        let created = CreateAppContainerProfile(name.as_ptr(), name.as_ptr(), name.as_ptr(), null(), 0, &mut sid);
        if created < 0 {
            let derived = DeriveAppContainerSidFromAppContainerName(name.as_ptr(), &mut sid);
            if derived < 0 {
                return Err(format!("no se pudo crear el contenedor ({created:#x}, {derived:#x})"));
            }
        }
        // Sin este permiso el hijo no puede leer su propio .exe. Solo se escribe
        // la primera vez (o tras actualizar el navegador); puede fallar en carpetas
        // de solo lectura que ya lo permiten, y entonces decide la prueba de abajo.
        let first_time = !has_access(&exe, sid);
        if first_time {
            grant_read_execute(&exe, sid);
        }

        let mut text = null_mut();
        let ok = ConvertSidToStringSidW(sid, &mut text);
        FreeSid(sid);
        if ok == 0 {
            return Err(last_error("ConvertSidToStringSid"));
        }
        let len = (0..).take_while(|&i| *text.add(i) != 0).count();
        let result = String::from_utf16_lossy(std::slice::from_raw_parts(text, len));
        LocalFree(text.cast());
        (result, first_time)
    };

    if first_time {
        // Prueba: crear un hijo dentro, sin llegar a ejecutarlo.
        let child = Child::create_suspended(&sid_text, &["--content-process"])?;
        unsafe { TerminateProcess(child.process, 0) };
    }
    Ok(sid_text)
}

/// ¿El archivo ya permite a `sid` leerlo y ejecutarlo?
unsafe fn has_access(path: &std::path::Path, sid: PSID) -> bool {
    let path = wide(path);
    let mut dacl: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    if GetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut dacl, null_mut(), &mut descriptor) != 0 {
        return false;
    }
    let mut found = false;
    if !dacl.is_null() {
        for index in 0..u32::from((*dacl).AceCount) {
            let mut ace: *mut core::ffi::c_void = null_mut();
            if GetAce(dacl, index, &mut ace) == 0 {
                continue;
            }
            let allowed = ace.cast::<ACCESS_ALLOWED_ACE>();
            // Tipo 0: entrada que concede. 0x20: FILE_EXECUTE.
            if (*allowed).Header.AceType == 0
                && (*allowed).Mask & 0x20 != 0
                && EqualSid(std::ptr::addr_of_mut!((*allowed).SidStart).cast(), sid) != 0
            {
                found = true;
                break;
            }
        }
    }
    LocalFree(descriptor);
    found
}

/// Añade al archivo el permiso de lectura y ejecución para `sid`.
unsafe fn grant_read_execute(path: &std::path::Path, sid: PSID) {
    let path = wide(path);
    let mut old: *mut ACL = null_mut();
    let mut descriptor: PSECURITY_DESCRIPTOR = null_mut();
    if GetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), &mut old, null_mut(), &mut descriptor) != 0 {
        return;
    }
    let access = EXPLICIT_ACCESS_W {
        grfAccessPermissions: 0x0012_00A9, // FILE_GENERIC_READ | FILE_GENERIC_EXECUTE
        grfAccessMode: GRANT_ACCESS,
        grfInheritance: 0,
        Trustee: TRUSTEE_W {
            pMultipleTrustee: null_mut(),
            MultipleTrusteeOperation: NO_MULTIPLE_TRUSTEE,
            TrusteeForm: TRUSTEE_IS_SID,
            TrusteeType: TRUSTEE_IS_UNKNOWN,
            ptstrName: sid.cast(),
        },
    };
    let mut new: *mut ACL = null_mut();
    if SetEntriesInAclW(1, &access, old, &mut new) == 0 {
        SetNamedSecurityInfoW(path.as_ptr(), SE_FILE_OBJECT, DACL_SECURITY_INFORMATION, null_mut(), null_mut(), new, null());
        LocalFree(new.cast());
    }
    LocalFree(descriptor);
}

/// Un hijo recién creado, todavía sin ejecutar.
struct Child {
    process: HANDLE,
    thread: HANDLE,
    pid: u32,
}

impl Drop for Child {
    fn drop(&mut self) {
        unsafe {
            CloseHandle(self.thread);
            CloseHandle(self.process);
        }
    }
}

impl Child {
    fn create_suspended(sid_text: &str, args: &[&str]) -> Result<Child, String> {
        let exe = std::env::current_exe().map_err(|e| e.to_string())?;
        // Los argumentos son internos (una opción y un UUID): no necesitan escapado.
        let mut command_line = wide(format!("\"{}\" {}", exe.display(), args.join(" ")));
        let folder = wide(exe.parent().ok_or("el ejecutable no tiene carpeta")?);
        let environment = environment_block();
        let log = std::env::var_os("MERCBAVE_SANDBOX_LOG")
            .and_then(|path| std::fs::OpenOptions::new().create(true).append(true).open(path).ok());

        unsafe {
            let mut sid: PSID = null_mut();
            if ConvertStringSidToSidW(wide(sid_text).as_ptr(), &mut sid) == 0 {
                return Err(last_error("SID no válido"));
            }
            let mut size = 0;
            InitializeProcThreadAttributeList(null_mut(), 2, 0, &mut size);
            let mut memory = vec![0u64; size.div_ceil(8)];
            let list = memory.as_mut_ptr() as LPPROC_THREAD_ATTRIBUTE_LIST;
            if InitializeProcThreadAttributeList(list, 2, 0, &mut size) == 0 {
                LocalFree(sid);
                return Err(last_error("InitializeProcThreadAttributeList"));
            }
            let capabilities =
                SECURITY_CAPABILITIES { AppContainerSid: sid, Capabilities: null_mut(), CapabilityCount: 0, Reserved: 0 };
            let mitigations = MITIGATIONS;
            let attributes_ok = UpdateProcThreadAttribute(
                list,
                0,
                PROC_THREAD_ATTRIBUTE_SECURITY_CAPABILITIES as usize,
                (&capabilities as *const SECURITY_CAPABILITIES).cast(),
                size_of::<SECURITY_CAPABILITIES>(),
                null_mut(),
                null(),
            ) != 0
                && UpdateProcThreadAttribute(
                    list,
                    0,
                    PROC_THREAD_ATTRIBUTE_MITIGATION_POLICY as usize,
                    (&mitigations as *const u64).cast(),
                    size_of::<u64>(),
                    null_mut(),
                    null(),
                ) != 0;

            let mut startup: STARTUPINFOEXW = std::mem::zeroed();
            startup.StartupInfo.cb = size_of::<STARTUPINFOEXW>() as u32;
            startup.lpAttributeList = list;
            if let Some(file) = &log {
                use std::os::windows::io::AsRawHandle;
                let handle = file.as_raw_handle() as HANDLE;
                SetHandleInformation(handle, HANDLE_FLAG_INHERIT, HANDLE_FLAG_INHERIT);
                startup.StartupInfo.dwFlags = STARTF_USESTDHANDLES;
                startup.StartupInfo.hStdOutput = handle;
                startup.StartupInfo.hStdError = handle;
            }
            let mut info: PROCESS_INFORMATION = std::mem::zeroed();
            let created = attributes_ok
                && CreateProcessW(
                    null(),
                    command_line.as_mut_ptr(),
                    null(),
                    null(),
                    log.is_some().into(),
                    CREATE_SUSPENDED | CREATE_NO_WINDOW | CREATE_UNICODE_ENVIRONMENT | EXTENDED_STARTUPINFO_PRESENT,
                    environment.as_ptr().cast(),
                    folder.as_ptr(),
                    &startup.StartupInfo,
                    &mut info,
                ) != 0;
            let error = (!created).then(|| last_error("no se pudo crear el proceso aislado"));
            DeleteProcThreadAttributeList(list);
            LocalFree(sid);
            match error {
                Some(error) => Err(error),
                None => Ok(Child { process: info.hProcess, thread: info.hThread, pid: info.dwProcessId }),
            }
        }
    }
}

fn environment_block() -> Vec<u16> {
    let mut variables: Vec<(String, std::ffi::OsString)> = std::env::vars_os()
        .filter_map(|(k, v)| Some((k.into_string().ok()?, v)))
        .filter(|(k, _)| ENVIRONMENT.iter().any(|a| a.eq_ignore_ascii_case(k)))
        .collect();
    // Windows espera el bloque ordenado por nombre.
    variables.sort_by_key(|(k, _)| k.to_ascii_uppercase());
    let mut block = Vec::new();
    for (name, value) in variables {
        block.extend(name.encode_utf16());
        block.push(u16::from(b'='));
        block.extend(value.encode_wide());
        block.push(0);
    }
    block.push(0);
    block
}

/// Mete el proceso en un job propio. El job se cierra (y mata al hijo) cuando
/// termina el proceso principal, porque su handle no se cierra nunca.
unsafe fn confine(process: HANDLE) -> Result<(), String> {
    for ui_limits in [true, false] {
        let job = CreateJobObjectW(null(), null());
        if job.is_null() {
            return Err(last_error("CreateJobObject"));
        }
        let mut limits: JOBOBJECT_EXTENDED_LIMIT_INFORMATION = std::mem::zeroed();
        limits.BasicLimitInformation.LimitFlags = JOB_OBJECT_LIMIT_ACTIVE_PROCESS
            | JOB_OBJECT_LIMIT_DIE_ON_UNHANDLED_EXCEPTION
            | JOB_OBJECT_LIMIT_KILL_ON_JOB_CLOSE;
        limits.BasicLimitInformation.ActiveProcessLimit = 1;
        let mut ok = SetInformationJobObject(
            job,
            JobObjectExtendedLimitInformation,
            (&limits as *const JOBOBJECT_EXTENDED_LIMIT_INFORMATION).cast(),
            size_of_val(&limits) as u32,
        ) != 0;
        if ui_limits {
            let ui = JOBOBJECT_BASIC_UI_RESTRICTIONS {
                UIRestrictionsClass: JOB_OBJECT_UILIMIT_DESKTOP
                    | JOB_OBJECT_UILIMIT_DISPLAYSETTINGS
                    | JOB_OBJECT_UILIMIT_EXITWINDOWS
                    | JOB_OBJECT_UILIMIT_GLOBALATOMS
                    | JOB_OBJECT_UILIMIT_HANDLES
                    | JOB_OBJECT_UILIMIT_READCLIPBOARD
                    | JOB_OBJECT_UILIMIT_SYSTEMPARAMETERS
                    | JOB_OBJECT_UILIMIT_WRITECLIPBOARD,
            };
            ok &= SetInformationJobObject(
                job,
                JobObjectBasicUIRestrictions,
                (&ui as *const JOBOBJECT_BASIC_UI_RESTRICTIONS).cast(),
                size_of_val(&ui) as u32,
            ) != 0;
        }
        if ok && AssignProcessToJobObject(job, process) != 0 {
            return Ok(());
        }
        // Windows no anida un job con límites de interfaz dentro de otro (por
        // ejemplo si el navegador se abrió desde un programa que usa jobs).
        CloseHandle(job);
    }
    Err(last_error("no se pudo asignar el job object"))
}

/// Arranca este ejecutable con `args` dentro del contenedor. Devuelve su PID.
pub fn spawn(sid: &str, args: &[&str]) -> Result<u32, String> {
    let child = Child::create_suspended(sid, args)?;
    unsafe {
        if let Err(error) = confine(child.process) {
            TerminateProcess(child.process, 1);
            return Err(error);
        }
        ResumeThread(child.thread);
    }
    Ok(child.pid)
}

/// Qué puede hacer el proceso actual. Solo para las pruebas del sandbox.
pub fn self_check() -> String {
    let profile = std::env::var("USERPROFILE").unwrap_or_default();
    let probe = format!("{profile}\\mercbave-sandbox-prueba.tmp");
    let writes = std::fs::write(&probe, b"x").is_ok();
    let _ = std::fs::remove_file(&probe);
    let reads = std::fs::read_dir(format!("{profile}\\Documents")).is_ok();
    let network = std::net::TcpStream::connect_timeout(&([1, 1, 1, 1], 443).into(), std::time::Duration::from_secs(2)).is_ok();
    let programs = std::process::Command::new("cmd").args(["/c", "exit"]).status().is_ok();
    format!("pid={} escribe={writes} lee={reads} red={network} programas={programs}", std::process::id())
}
