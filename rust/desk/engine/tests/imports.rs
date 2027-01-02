//! Windows 10 is prepared on paper only, so this is what stands for a run on it: a program that asks for a function its
//! Windows does not have never starts. Every function below was looked up: all of them are in Windows 10 2004 (build 19041).
//! A new one fails here until its "Minimum supported client" is read in the documentation and it is written down.
use std::collections::BTreeSet;

/// What the standard library and the C runtime ask of these is as old as Windows 10 1507, the oldest that Rust itself supports.
const SYSTEM: [&str; 4] = ["kernel32.dll", "ntdll.dll", "api-ms-win-core-synch-l1-2-0.dll", "bcryptprimitives.dll"];
/// Newer than 19041, and in reach of the bindings of Windows: never.
const NEVER: [&str; 6] = ["GetMachineTypeAttributes", "SetProcessDefaultCpuSetMasks", "GetTempPath2W", "ConvertToInterruptEvent", "CreatePseudoConsoleAsUser", "ReleasePseudoConsole"];
const KNOWN: &str = "
advapi32 RegCloseKey RegCreateKeyExW RegDeleteValueW RegEnumKeyExW RegEnumValueW RegOpenKeyExW RegQueryValueExW RegSetValueExW
api-ms-win-core-winrt-l1-1-0 RoGetActivationFactory
api-ms-win-shcore-scaling-l1-1-1 GetDpiForMonitor
combase CoCreateFreeThreadedMarshaler CoIncrementMTAUsage CoTaskMemFree
d2d1 D2D1CreateDevice
d3d11 D3D11CreateDevice
d3dcompiler_47 D3DCompile
dcomp DCompositionCreateDevice
dwmapi DwmGetWindowAttribute DwmQueryThumbnailSourceSize DwmRegisterThumbnail DwmSetWindowAttribute DwmUnregisterThumbnail DwmUpdateThumbnailProperties
dwrite DWriteCreateFactory
dxgi CreateDXGIFactory1
gdi32 CreateRectRgn D3DKMTOpenAdapterFromLuid D3DKMTQueryAdapterInfo DeleteObject GetDIBits GetObjectW
iphlpapi GetBestInterface GetExtendedTcpTable GetIfEntry2
mfplat MFCreateAttributes MFCreateDXGIDeviceManager MFCreateMediaType MFStartup
mfreadwrite MFCreateSourceReaderFromURL
ole32 CoCreateInstance CoInitializeEx CoTaskMemFree CoUninitialize PropVariantClear OleInitialize RegisterDragDrop RevokeDragDrop
oleacc AccessibleObjectFromPoint
oleaut32 GetErrorInfo SetErrorInfo SysAllocStringLen SysFreeString SysStringLen VariantClear
pdh PdhAddEnglishCounterW PdhCollectQueryData PdhGetFormattedCounterArrayW PdhOpenQueryW
powrprof SetSuspendState
propsys PropVariantToBSTR VariantToInt32
psapi GetProcessMemoryInfo
shell32 ExtractIconExW SHAppBarMessage SHCreateItemFromParsingName SHCreateShellItemArrayFromIDLists SHGetPropertyStoreForWindow SHParseDisplayName SHQueryRecycleBinW SHQueryUserNotificationState ShellExecuteW ILCreateFromPathW ILFindLastID ILFree SHGetKnownFolderPath SHGetDesktopFolder
user32 ClientToScreen ScreenToClient AddClipboardFormatListener AllowSetForegroundWindow CallNextHookEx ChangeWindowMessageFilterEx CloseClipboard CreateWindowExW DefWindowProcW DestroyWindow DispatchMessageW EmptyClipboard EnumDisplayDevicesW EnumDisplayMonitors EnumWindows FindWindowExW GetAncestor GetAsyncKeyState GetClassNameW GetDoubleClickTime GetClipboardData GetCursorPos GetDC GetForegroundWindow GetLastInputInfo GetIconInfo GetKeyState GetLastActivePopup GetMessageW GetMonitorInfoW GetSystemMetrics GetWindow GetWindowLongPtrW GetWindowPlacement GetWindowRect GetWindowTextLengthW GetWindowTextW GetWindowThreadProcessId IsClipboardFormatAvailable IsHungAppWindow IsIconic IsWindow IsWindowVisible KillTimer LoadCursorW LockWorkStation MapWindowPoints MonitorFromPoint MsgWaitForMultipleObjectsEx OpenClipboard PeekMessageW PostMessageW PostQuitMessage RedrawWindow RegisterClassW RegisterClipboardFormatW RegisterHotKey RegisterPowerSettingNotification RegisterShellHookWindow RegisterWindowMessageW ReleaseCapture ReleaseDC SendInput SendMessageTimeoutW SendNotifyMessageW SetCapture SetClipboardData SetForegroundWindow SetLayeredWindowAttributes SetParent SetPropW SetTimer SetWinEventHook SetWindowLongPtrW SetWindowPos SetWindowRgn SetWindowsHookExW ShowWindow ShowWindowAsync SwitchToThisWindow SystemParametersInfoW TrackMouseEvent TranslateMessage UnhookWinEvent UnhookWindowsHookEx SetCursorPos WindowFromPoint DestroyMenu CreatePopupMenu GetMenuItemInfoW GetMenuItemCount
wtsapi32 WTSRegisterSessionNotification
";

fn number(b: &[u8], at: usize, n: usize) -> usize {
    b[at..at + n].iter().rev().fold(0, |a, x| a << 8 | usize::from(*x))
}
/// (library, function, asked for only when used) of a 64-bit program.
fn imports(b: &[u8]) -> Vec<(String, String, bool)> {
    let pe = number(b, 60, 4);
    let (sections, optional) = (number(b, pe + 6, 2), pe + 24);
    let table = optional + number(b, pe + 20, 2);
    let at = |rva: usize| (0..sections).map(|n| table + n * 40).find_map(|s| {
        let (va, len, raw) = (number(b, s + 12, 4), number(b, s + 8, 4).max(number(b, s + 16, 4)), number(b, s + 20, 4));
        (va..va + len).contains(&rva).then(|| raw + rva - va)
    }).unwrap();
    let text = |rva: usize| b[at(rva)..].iter().take_while(|c| **c != 0).map(|c| *c as char).collect::<String>();
    let mut all = vec![];
    // the ordinary ones, and the ones that wait
    for (late, folder, size, name, names) in [(false, 1, 20, 12, 0), (true, 13, 32, 4, 16)] {
        let start = number(b, optional + 112 + folder * 8, 4);
        let mut d = if start == 0 { continue } else { at(start) };
        while number(b, d + name, 4) != 0 {
            let library = text(number(b, d + name, 4)).to_lowercase();
            let mut f = at(number(b, d + names, 4));
            while number(b, f, 8) != 0 {
                let v = number(b, f, 8);
                all.push((library.clone(), if v >> 63 == 1 { format!("#{}", v & 0xFFFF) } else { text(v + 2) }, late));
                f += 8;
            }
            d += size;
        }
    }
    all
}

#[test]
fn nothing_newer_than_the_oldest_windows() {
    let all = imports(&std::fs::read(env!("CARGO_BIN_EXE_DarkHubDesk")).unwrap());
    let known: BTreeSet<(String, &str)> = KNOWN.lines().filter_map(|l| l.split_once(' ')).flat_map(|(d, l)| l.split(' ').map(move |f| (format!("{d}.dll"), f))).collect();
    let new: Vec<_> = all.iter().filter(|(d, f, _)| NEVER.contains(&f.as_str()) || !SYSTEM.contains(&d.as_str()) && !known.contains(&(d.clone(), f))).collect();
    assert!(all.len() > 100 && new.is_empty(), "look up the Windows that brought these: {new:?}");
    // Windows N has no Media Foundation: only when a video is opened
    assert!(all.iter().any(|x| x.0 == "mfplat.dll") && all.iter().filter(|x| x.0.starts_with("mf")).all(|x| x.2));
}
