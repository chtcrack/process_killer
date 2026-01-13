#![windows_subsystem = "windows"]
use iced::widget::{button, column, container, row, text, text_input, scrollable};
use iced::Element;
use iced::Font;
use iced::Subscription;
use std::env;
use std::fs::{File, OpenOptions};
use std::io::{self, BufRead, Write};
use std::path::Path;
use std::process::exit;
use std::ptr::{null, null_mut};
use std::thread;
use std::time::{Duration, SystemTime, UNIX_EPOCH};
use sysinfo::{System, ProcessesToUpdate, ProcessRefreshKind, MINIMUM_CPU_UPDATE_INTERVAL};
// tray_icon 相关导入已注释，因为未使用
// use tray_icon::{Icon, TrayIconBuilder};
use widestring::{WideCString, WideString};
use winapi::shared::{
    minwindef::{DWORD, FALSE, MAX_PATH, TRUE},
    windef::{HWND, RECT},
};
use winapi::um::libloaderapi::GetModuleFileNameW;
use winapi::um::sysinfoapi::GetComputerNameExW;

use winapi::um::tlhelp32::{
    CreateToolhelp32Snapshot, Process32FirstW, Process32NextW, PROCESSENTRY32W, TH32CS_SNAPPROCESS,
};
use winapi::um::winnt::{
    PROCESS_QUERY_LIMITED_INFORMATION,
    PROCESS_TERMINATE,
};
use winapi::um::winuser::{
    FindWindowW,
    ShowWindow,
    SW_HIDE,
    SW_SHOW,
    WM_USER,
    // 以下导入已注释，因为未使用
    // GetCursorPos,
    // SetForegroundWindow,
    // CreatePopupMenu,
    // AppendMenuW,
    // TrackPopupMenu,
    // SendMessageW,
    // DestroyMenu,
    // MF_STRING,
    // MF_SEPARATOR,
    // TPM_LEFTALIGN,
    // TPM_TOPALIGN,
    // TPM_RETURNCMD,
    // WM_DESTROY,
    // WM_COMMAND,
    // SW_MINIMIZE,
};
use winapi::um::shellapi::{
    NOTIFYICONDATAW,
    NIF_MESSAGE,
    NIF_ICON,
    NIF_TIP,
    NIM_ADD,
    NIM_DELETE,
    // NIM_MODIFY, // 未使用
    Shell_NotifyIconW,
};
// use winapi::shared::windef::HMENU; // 未使用
// use winapi::shared::basetsd::DWORD_PTR; // 未使用
use winapi::um::{
    handleapi::{CloseHandle, INVALID_HANDLE_VALUE},
    processthreadsapi::{OpenProcess, TerminateProcess},
    shellapi::ShellExecuteW,
    winuser::{EnumWindows, GetWindowRect, GetWindowThreadProcessId, IsWindowVisible},
};
const SYSTEM_FONT: Font = Font::with_name("Microsoft YaHei"); // Windows
                                                             // 检查是否以管理员身份运行
fn is_running_as_admin() -> bool {
    unsafe {
        // 尝试以PROCESS_QUERY_LIMITED_INFORMATION权限打开system进程
        let h_process = OpenProcess(
            PROCESS_QUERY_LIMITED_INFORMATION,
            FALSE, 4, // System进程的PID通常为4
        );

        if !h_process.is_null() {
            CloseHandle(h_process);
            return true;
        }
        false
    }
}

// 提升到管理员权限
fn elevate_to_admin() {
    let mut module_path: [u16; MAX_PATH + 1] = [0; MAX_PATH + 1];
    let path_len =
        unsafe { GetModuleFileNameW(null_mut(), module_path.as_mut_ptr(), MAX_PATH as DWORD) };

    if path_len > 0 {
        // 设置"runas"动词以请求管理员权限
        if let Ok(runas) = WideCString::from_str("runas") {
            // 设置命令行参数，标记这是提升权限后的实例
            if let Ok(elevated_param) = WideCString::from_str("--elevated") {
                unsafe {
                    ShellExecuteW(
                        null_mut() as HWND,
                        runas.as_ptr(),
                        module_path.as_ptr(),
                        elevated_param.as_ptr(),
                        null(),
                        1, // SW_NORMAL
                    );
                }
            }
        }
    }
}

// 进程配置结构体
#[derive(Debug, Clone)]
struct ProcessConfig {
    name: String,
    auto_detect: bool,
}

// 进程窗口信息结构体
#[derive(Debug, Clone)]
struct ProcessWindowInfo {
    pid: u32,
    #[allow(dead_code)]
    hwnd: HWND,
    width: i32,
    height: i32,
    visible: bool,
}

// 系统进程结构体
#[derive(Debug, Clone)]
struct SystemProcess {
    name: String,
    pid: u32,
    memory: u64,
    cpu_usage: f32,
}

#[derive(Debug, Clone)]
enum Message {
    AddProcess,
    RemoveProcess(usize),
    NewProcessChanged(String),
    ToggleNewProcessAutoDetect,
    CleanProcesses,
    #[allow(dead_code)]
    LoadConfig,
    #[allow(dead_code)]
    SaveConfig,
    RefreshProcesses,
    #[allow(dead_code)]
    ShowContextMenu(usize),
    #[allow(dead_code)]
    HideContextMenu,
    AddSystemProcess(usize),
    #[allow(dead_code)]
    TimerTick,
    GetSystemProcesses,
    ToggleAutoDetect(usize),
    // 托盘相关消息
    #[allow(dead_code)]
    ShowWindow,
    #[allow(dead_code)]
    HideWindow,
    #[allow(dead_code)]
    ExitApp,
    // 关闭对话框相关消息
    ToggleCloseDialog,
    ConfirmExit,
    MinimizeToTray,
}

struct ProcessKillerApp {
    processes: Vec<ProcessConfig>,
    new_process: String,
    new_process_auto_detect: bool,
    message: String,
    system_processes: Vec<SystemProcess>,
    show_context_menu: bool,
    selected_process: Option<usize>,
    #[allow(dead_code)]
    context_menu_position: (f32, f32),
    // 托盘相关状态
    is_visible: bool,
    #[allow(dead_code)]
    window_position: Option<(f32, f32)>,
    #[allow(dead_code)]
    window_size: Option<(f32, f32)>,
    // 对话框状态
    show_close_dialog: bool,
    // sysinfo实例，用于持续跟踪系统状态
    sys: System,
}

impl Default for ProcessKillerApp {
    fn default() -> Self {
        // 初始化sysinfo实例
        let mut sys = System::new_all();
        // 首次刷新，获取初始数据
        sys.refresh_all();
        // 等待MINIMUM_CPU_UPDATE_INTERVAL，因为CPU使用率基于时间差计算
        std::thread::sleep(MINIMUM_CPU_UPDATE_INTERVAL);
        
        let mut app = Self {
            processes: Vec::new(),
            new_process: String::new(),
            new_process_auto_detect: false,
            message: String::new(),
            system_processes: Vec::new(),
            show_context_menu: false,
            selected_process: None,
            context_menu_position: (0.0, 0.0),
            // 托盘相关字段初始化
            is_visible: true,
            window_position: None,
            window_size: None,
            // 对话框状态初始化
            show_close_dialog: false,
            // 初始化sysinfo实例
            sys,
        };
        // 应用启动时自动加载配置文件
        app.load_config_file();
        // 应用启动时获取系统进程列表
        app.update_system_processes();
        app
    }
}

impl ProcessKillerApp {
    #[allow(dead_code)]
    fn new() -> Self {
        let mut app = Self::default();
        app.load_config_file();
        app
    }
    
    // 获取当前计算机名称
    fn get_computer_name() -> String {
        use winapi::um::sysinfoapi::COMPUTER_NAME_FORMAT;
        
        unsafe {
            const MAX_COMPUTERNAME_LENGTH: usize = 15;
            let mut buffer: [u16; MAX_COMPUTERNAME_LENGTH + 1] = [0; MAX_COMPUTERNAME_LENGTH + 1];
            let mut size = buffer.len() as DWORD;
            
            // 使用GetComputerNameExW函数，参数0表示获取NetBIOS名称
            if GetComputerNameExW(0 as COMPUTER_NAME_FORMAT, buffer.as_mut_ptr(), &mut size as *mut DWORD) == TRUE {
                // 计算实际计算机名称的长度
                let len = (0..MAX_COMPUTERNAME_LENGTH + 1)
                    .take_while(|&i| buffer[i] != 0)
                    .count();
                
                // 将宽字符串转换为String
                WideString::from_ptr(buffer.as_ptr(), len)
                    .to_string_lossy()
                    .to_string()
            } else {
                // 如果获取失败，返回默认名称
                "unknown_computer".to_string()
            }
        }
    }
    
  // 获取系统进程列表
    fn get_system_processes(&self) -> Vec<SystemProcess> {
        let mut processes = Vec::new();
        
        // 获取CPU核心数量，用于将CPU使用率转换为0-100%的范围
        let cpu_count = self.sys.cpus().len() as f32;
        
        // 遍历所有进程，获取信息
        for (pid, proc) in self.sys.processes() {
            let name = proc.name().to_string_lossy().to_string();
            let pid = pid.as_u32() as u32;
            let memory = proc.memory(); // 获取内存使用量（字节）
            let cpu_usage = proc.cpu_usage() / cpu_count; // 获取CPU使用率并转换为0-100%范围
            
            processes.push(SystemProcess {
                name,
                pid,
                memory,
                cpu_usage,
            });
        }
        
        processes
    }
    
    // 更新系统进程列表
    fn update_system_processes(&mut self) {
        let mut processes = Vec::new();
        
        // 刷新系统进程信息，包括CPU使用率
        self.sys.refresh_processes_specifics(
            ProcessesToUpdate::All,
            true,
            ProcessRefreshKind::nothing().with_cpu()
        );
        
        // 获取CPU核心数量，用于将CPU使用率转换为0-100%的范围
        let cpu_count = self.sys.cpus().len() as f32;
        
        // 遍历所有进程，获取信息
        for (pid, proc) in self.sys.processes() {
            let name = proc.name().to_string_lossy().to_string();
            let pid = pid.as_u32() as u32;
            let memory = proc.memory(); // 获取内存使用量（字节）
            let cpu_usage = proc.cpu_usage() / cpu_count; // 获取CPU使用率并转换为0-100%范围
            
            processes.push(SystemProcess {
                name,
                pid,
                memory,
                cpu_usage,
            });
        }
        
        // 按CPU使用率降序排序，CPU占用最高的进程排在前面
        processes.sort_by(|a, b| b.cpu_usage.partial_cmp(&a.cpu_usage).unwrap_or(std::cmp::Ordering::Equal));
        
        // 更新系统进程列表
        self.system_processes = processes;
    }
    

    
    // 获取应用窗口句柄
    fn get_window_handle(&self) -> HWND {
        unsafe {
            // 查找窗口，使用窗口标题
            if let Ok(window_title) = WideCString::from_str("进程清理工具 - GUI版") {
                FindWindowW(null_mut(), window_title.as_ptr())
            } else {
                null_mut()
            }
        }
    }
    
    // 显示窗口
    fn show_window(&self) {
        unsafe {
            let hwnd = self.get_window_handle();
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_SHOW);
            }
        }
    }
    
    // 隐藏窗口
    fn hide_window(&self) {
        unsafe {
            let hwnd = self.get_window_handle();
            if !hwnd.is_null() {
                ShowWindow(hwnd, SW_HIDE);
            }
        }
    }
}

// 独立的update函数
fn update(app: &mut ProcessKillerApp, message: Message) {
    match message {
        Message::AddProcess => {
            if !app.new_process.trim().is_empty() {
                app.processes.push(ProcessConfig {
                    name: app.new_process.trim().to_string(),
                    auto_detect: app.new_process_auto_detect,
                });
                app.new_process.clear();
                app.new_process_auto_detect = false;
                app.save_config_file();
                app.message = String::from("进程已添加");
            } else {
                app.message = String::from("进程名不能为空");
            }
        },
        Message::ToggleNewProcessAutoDetect => {
            app.new_process_auto_detect = !app.new_process_auto_detect;
        },
        Message::RemoveProcess(index) => {
            if index < app.processes.len() {
                app.processes.remove(index);
                app.save_config_file();
                app.message = String::from("进程已删除");
            }
        }
        Message::NewProcessChanged(text) => {
            app.new_process = text;
        }
        Message::CleanProcesses => {
            app.clean_processes();
        }
        Message::LoadConfig => {
            app.load_config_file();
            app.message = String::from("配置已加载");
        }
        Message::SaveConfig => {
            app.save_config_file();
            app.message = String::from("配置已保存");
        }
        Message::RefreshProcesses => {
            app.load_config_file();
            app.message = String::from("进程列表已刷新");
        }
        Message::ShowContextMenu(index) => {
            app.selected_process = Some(index);
            app.show_context_menu = true;
        }
        Message::HideContextMenu => {
            app.show_context_menu = false;
            app.selected_process = None;
        }
        Message::AddSystemProcess(index) => {
            // 先获取进程名称，避免借用冲突
            let process_info = app.system_processes.get(index).map(|p| {
                let name = p.name.clone();
                (name.clone(), name)
            });
            
            if let Some((full_name, process_name)) = process_info {
                // 保留完整的进程名（包括.exe后缀）
                // 检查是否已存在（忽略大小写和.exe后缀）
                let process_base_name = if process_name.to_lowercase().ends_with(".exe") {
                    &process_name[0..process_name.len()-4]
                } else {
                    &process_name
                };
                
                let already_exists = app.processes.iter().any(|p| {
                    let p_base = if p.name.to_lowercase().ends_with(".exe") {
                        &p.name[0..p.name.len()-4]
                    } else {
                        &p.name
                    };
                    p_base.to_lowercase() == process_base_name.to_lowercase()
                });
                
                if !already_exists {
                    app.processes.push(ProcessConfig {
                        name: process_name,
                        auto_detect: false,
                    });
                    app.save_config_file();
                    app.message = format!("进程 {} 已添加到配置", full_name);
                } else {
                    app.message = format!("进程 {} 已存在于配置中", full_name);
                }
            }
            app.show_context_menu = false;
            app.selected_process = None;
        },
        Message::TimerTick => {
            app.update_system_processes();
        },
        Message::GetSystemProcesses => {
            app.update_system_processes();
            app.message = String::from("系统进程列表已刷新");
        },
        Message::ToggleAutoDetect(index) => {
            if index < app.processes.len() {
                app.processes[index].auto_detect = !app.processes[index].auto_detect;
                app.save_config_file();
                app.message = format!("进程 {} 的自动检测状态已更新", app.processes[index].name);
            }
        },
        // 托盘相关消息处理
        Message::ShowWindow => {
            app.is_visible = true;
            app.show_window();
        },
        Message::HideWindow => {
            app.is_visible = false;
            app.hide_window();
        },
        Message::ExitApp => {
            std::process::exit(0);
        },
        // 关闭对话框相关消息处理
        Message::ToggleCloseDialog => {
            app.show_close_dialog = !app.show_close_dialog;
        },
        Message::ConfirmExit => {
            std::process::exit(0);
        },
        Message::MinimizeToTray => {
            app.is_visible = false;
            app.hide_window();
            app.show_close_dialog = false;
        },
    }
}

// 独立的view函数
fn view(app: &ProcessKillerApp) -> Element<'_, Message> {
    let mut content = column![]
        .spacing(15);

    // 标题
    content = content.push(
        text("进程清理工具 - GUI版")
            .size(28)
            .font(SYSTEM_FONT)
    );

    // 状态消息
    content = content.push(
        text(&app.message)
            .size(14)
            .font(SYSTEM_FONT)
    );

    // 操作按钮组
    content = content.push(
        row![
            button(text("清理进程").font(SYSTEM_FONT))
                .on_press(Message::CleanProcesses),
            button(text("刷新列表").font(SYSTEM_FONT))
                .on_press(Message::RefreshProcesses),
            button(text("刷新系统进程").font(SYSTEM_FONT))
                .on_press(Message::GetSystemProcesses),
            button(text("关闭").font(SYSTEM_FONT))
                .on_press(Message::ToggleCloseDialog)
        ]
        .spacing(15)
        .align_y(iced::Alignment::Center)
        .width(iced::Length::Fill)
    );

    // 已配置进程列表标题
    content = content.push(
        text("已配置进程列表:")
            .size(18)
            .font(SYSTEM_FONT)
    );

    // 显示已配置进程列表
    if app.processes.is_empty() {
        content = content.push(
            text("暂无进程")
                .size(14)
                .font(SYSTEM_FONT)
        );
    } else {
        for (index, process) in app.processes.iter().enumerate() {
            content = content.push(
                row![
                    text(&process.name).size(14).font(SYSTEM_FONT).width(iced::Length::FillPortion(3)),
                    text(format!("自动检测: {}", if process.auto_detect { "是" } else { "否" }))
                        .size(14)
                        .font(SYSTEM_FONT)
                        .width(iced::Length::FillPortion(2)),
                    button(text(if process.auto_detect { "关闭自动检测" } else { "开启自动检测" })
                        .font(SYSTEM_FONT)
                        .size(12))
                        .on_press(Message::ToggleAutoDetect(index))
                        .width(iced::Length::FillPortion(2)),
                    button(text("删除").font(SYSTEM_FONT).size(12))
                        .on_press(Message::RemoveProcess(index))
                        .width(iced::Length::FillPortion(1))
                ]
                .spacing(10)
                .align_y(iced::Alignment::Center)
                .width(iced::Length::Fill)
            );
        }
    }

    // 添加新进程部分
    content = content.push(
        text("手动添加新进程:")
            .size(18)
            .font(SYSTEM_FONT)
    );
    content = content.push(
        row![
            text_input("输入进程名", &app.new_process)
                .on_input(Message::NewProcessChanged)
                .size(14)
                .width(iced::Length::FillPortion(3)),
            text(if app.new_process_auto_detect { "自动检测: 开启" } else { "自动检测: 关闭" })
                .size(14)
                .font(SYSTEM_FONT)
                .width(iced::Length::FillPortion(2)),
            button(text(if app.new_process_auto_detect { "关闭自动检测" } else { "开启自动检测" })
                .font(SYSTEM_FONT)
                .size(12))
                .on_press(Message::ToggleNewProcessAutoDetect)
                .width(iced::Length::FillPortion(2)),
            button(text("添加").font(SYSTEM_FONT))
                .on_press(Message::AddProcess)
                .width(iced::Length::FillPortion(1))
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .width(iced::Length::Fill)
    );

    // 系统进程列表标题
    content = content.push(
        text("系统进程列表:")
            .size(18)
            .font(SYSTEM_FONT)
    );
    content = content.push(
        text("点击\"添加\"按钮可将进程添加到配置列表")
            .size(12)
            .font(SYSTEM_FONT)
    );

    // 显示系统进程列表
    let mut processes_column = column![];
    
    for (index, process) in app.system_processes.iter().enumerate() {
        let process_item = row![
            text(&process.name).size(14).font(SYSTEM_FONT).width(iced::Length::FillPortion(3)),
            text(format!("PID: {}", process.pid)).size(14).font(SYSTEM_FONT).width(iced::Length::FillPortion(2)),
            text(format!("内存: {} KB", process.memory / 1024)).size(14).font(SYSTEM_FONT).width(iced::Length::FillPortion(2)),
            text(format!("CPU: {:.1}%", process.cpu_usage)).size(14).font(SYSTEM_FONT).width(iced::Length::FillPortion(2)),
            button(text("添加").font(SYSTEM_FONT).size(12))
                .on_press(Message::AddSystemProcess(index))
                .width(iced::Length::FillPortion(1))
        ]
        .spacing(10)
        .align_y(iced::Alignment::Center)
        .width(iced::Length::Fill);
        
        processes_column = processes_column.push(process_item);
    }
    
    let system_process_list = scrollable(processes_column)
        .height(350)
        .width(iced::Length::Fill);
    content = content.push(system_process_list);

    // 主内容容器
    let main_content = container(content)
        .padding(25)
        .width(iced::Length::Fill)
        .max_width(1000);

    // 如果需要显示关闭确认对话框
    if app.show_close_dialog {
        // 创建对话框内容
        let dialog = column![]
            .push(
                text("确认关闭")
                    .size(20)
                    .font(SYSTEM_FONT)
            )
            .push(
                text("您确定要关闭应用程序吗？")
                    .size(16)
                    .font(SYSTEM_FONT)
            )
            .push(
                row![]
                    .push(
                        button(text("退出应用").font(SYSTEM_FONT))
                            .on_press(Message::ConfirmExit)
                    )
                    .push(
                        button(text("最小化到托盘").font(SYSTEM_FONT))
                            .on_press(Message::MinimizeToTray)
                    )
                    .spacing(10)
            )
            .spacing(15)
            .padding(20)
            .align_x(iced::Alignment::Center);

        // 返回带对话框的内容
        container(dialog)
            .width(iced::Length::Fixed(300.0))
            .height(iced::Length::Fixed(150.0))
            .into()
    } else {
        // 返回主内容
        main_content.into()
    }
}

// 订阅函数，用于实现定时器
fn subscription(_app: &ProcessKillerApp) -> Subscription<Message> {
    // 使用iced的内置定时器功能
    use iced::futures::stream::unfold;
    use std::time::Duration;
    
    Subscription::run(move || {
        unfold((), |_| async move {
            // 使用std::thread::sleep实现简单的定时器
            // 注意：在实际应用中，这不是最佳做法，但对于这个简单案例是可行的
            std::thread::sleep(Duration::from_secs(2));
            Some((Message::TimerTick, ()))
        })
    })
}

// 自动检测线程函数
fn auto_detect_thread() {
    loop {
        // 创建一个临时的ProcessKillerApp实例来使用其方法
        let app = ProcessKillerApp::default();
        
        // 执行自动检测和终止逻辑
        app.auto_detect_and_kill();
        
        // 休眠一段时间（5秒）
        thread::sleep(Duration::from_secs(5));
    }
}

// 托盘处理线程函数
fn tray_thread() {
    use winapi::shared::minwindef::{DWORD, UINT, WPARAM, LPARAM, LRESULT};
    use winapi::shared::basetsd::UINT_PTR;
    use winapi::shared::windef::POINT;
    use winapi::um::winuser::{LoadIconW, IDI_APPLICATION, RegisterClassExW, WNDCLASSEXW, CS_HREDRAW, CS_VREDRAW, WS_OVERLAPPEDWINDOW, CW_USEDEFAULT, CreateWindowExW, DefWindowProcW, MSG, TranslateMessage, DispatchMessageW, GetMessageW, GetCursorPos, CreatePopupMenu, AppendMenuW, TrackPopupMenu, TPM_LEFTALIGN, TPM_TOPALIGN, TPM_RETURNCMD, MF_STRING, SetForegroundWindow, DestroyMenu};
    use winapi::um::libloaderapi::GetModuleHandleW;
    
    // 定义托盘消息常量
    const TRAY_MESSAGE: UINT = WM_USER + 1;
    
    // 定义窗口过程函数
    unsafe extern "system" fn wnd_proc(hwnd: HWND, msg: UINT, wparam: WPARAM, lparam: LPARAM) -> LRESULT {
        match msg {
            // 托盘消息
            TRAY_MESSAGE => {
                // 处理托盘图标消息
                if lparam as UINT == 0x0205 { // WM_RBUTTONUP
                    // 创建菜单
                    let menu = unsafe { CreatePopupMenu() };
                    
                    // 添加菜单项
                    if let Ok(show_text) = WideCString::from_str("显示") {
                        unsafe { AppendMenuW(menu, MF_STRING, 1 as UINT_PTR, show_text.as_ptr()) };
                    }
                    
                    if let Ok(exit_text) = WideCString::from_str("退出") {
                        unsafe { AppendMenuW(menu, MF_STRING, 2 as UINT_PTR, exit_text.as_ptr()) };
                    }
                    
                    // 获取鼠标位置
                    let mut point = unsafe { std::mem::zeroed::<POINT>() };
                    unsafe { GetCursorPos(&mut point) };
                    
                    // 显示菜单
                    unsafe { SetForegroundWindow(hwnd) };
                    let result = unsafe {
                        TrackPopupMenu(
                            menu,
                            TPM_LEFTALIGN | TPM_TOPALIGN | TPM_RETURNCMD,
                            point.x,
                            point.y,
                            0,
                            hwnd,
                            null_mut(),
                        )
                    };
                    
                    // 处理菜单选择
                    match result {
                        // 显示窗口
                        1 => {
                            // 查找主窗口并显示
                        if let Ok(main_window_title) = WideCString::from_str("进程清理工具 - GUI版") {
                            let main_hwnd = unsafe { FindWindowW(null_mut(), main_window_title.as_ptr()) };
                            if !main_hwnd.is_null() {
                                unsafe { ShowWindow(main_hwnd, SW_SHOW) };
                            }
                        }
                        },
                        // 退出应用
                        2 => {
                            std::process::exit(0);
                        },
                        _ => {},
                    }
                    
                    // 销毁菜单
                    unsafe { DestroyMenu(menu) };
                }
            },
            // 其他消息
            _ => {
                return unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) };
            },
        }
        
        0
    }
    
    unsafe {
        // 注册窗口类
        let class_name = match WideCString::from_str("ProcessKillerTrayClass") {
            Ok(name) => name,
            Err(_) => return,
        };
        let window_title = match WideCString::from_str("ProcessKillerTrayWindow") {
            Ok(title) => title,
            Err(_) => return,
        };
        
        let wnd_class = WNDCLASSEXW {
            cbSize: std::mem::size_of::<WNDCLASSEXW>() as u32,
            style: CS_HREDRAW | CS_VREDRAW,
            lpfnWndProc: Some(wnd_proc),
            cbClsExtra: 0,
            cbWndExtra: 0,
            hInstance: GetModuleHandleW(null_mut()),
            hIcon: LoadIconW(null_mut(), IDI_APPLICATION),
            hCursor: null_mut(),
            hbrBackground: null_mut(),
            lpszMenuName: null_mut(),
            lpszClassName: class_name.as_ptr(),
            hIconSm: null_mut(),
        };
        
        RegisterClassExW(&wnd_class);
        
        // 创建隐藏窗口用于接收托盘消息
        let hwnd = CreateWindowExW(
            0,
            class_name.as_ptr(),
            window_title.as_ptr(),
            WS_OVERLAPPEDWINDOW,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            CW_USEDEFAULT,
            null_mut(),
            null_mut(),
            GetModuleHandleW(null_mut()),
            null_mut(),
        );
        
        // 初始化托盘图标
        let mut nid = std::mem::zeroed::<NOTIFYICONDATAW>();
        nid.cbSize = std::mem::size_of::<NOTIFYICONDATAW>() as DWORD;
        nid.hWnd = hwnd;
        nid.uID = 1;
        nid.uFlags = NIF_ICON | NIF_TIP | NIF_MESSAGE;
        nid.uCallbackMessage = TRAY_MESSAGE;
        nid.hIcon = LoadIconW(null_mut(), IDI_APPLICATION);
        
        // 设置托盘提示文本
        if let Ok(tooltip) = WideCString::from_str("进程清理工具 - GUI版") {
            for (i, &c) in tooltip.as_slice().iter().enumerate() {
                if i < nid.szTip.len() - 1 {
                    nid.szTip[i] = c;
                } else {
                    break;
                }
            }
        }
        
        // 添加托盘图标
        Shell_NotifyIconW(NIM_ADD, &mut nid);
        
        // 消息循环
        let mut msg = std::mem::zeroed::<MSG>();
        while GetMessageW(&mut msg, null_mut(), 0, 0) != 0 {
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        
        // 删除托盘图标
        Shell_NotifyIconW(NIM_DELETE, &mut nid);
    }
}

fn main() -> iced::Result {
    // 检查命令行参数，避免无限循环提升
    let args: Vec<String> = env::args().collect();
    if !args.contains(&"--elevated".to_string()) {
        // 如果不是以管理员身份运行，尝试提升权限
        if !is_running_as_admin() {
            elevate_to_admin();
            exit(0); // 退出当前非管理员实例
        }
    }

    // 启动自动检测线程
    thread::spawn(|| {
        auto_detect_thread();
    });
    
    // 启动托盘处理线程
    thread::spawn(|| {
        tray_thread();
    });

    // 使用正确的iced::application API
    iced::application(ProcessKillerApp::default, update, view)
        .title(|_: &_| "进程清理工具 - GUI版".to_string())
        .subscription(subscription)
        .exit_on_close_request(false)
        .run()
}

impl ProcessKillerApp {
    fn load_config_file(&mut self) {
        self.processes.clear();

        // 检查文件是否存在
        if !Path::new("config.txt").exists() {
            self.message = "配置文件不存在，将创建新文件".to_string();
            return;
        }

        match File::open("config.txt") {
            Ok(file) => {
                let reader = io::BufReader::new(file);
                for line in reader.lines() {
                    match line {
                        Ok(config_line) => {
                            let trimmed = config_line.trim();
                            if !trimmed.is_empty() {
                                // 解析新格式: 进程名.exe,标志位
                                let parts: Vec<&str> = trimmed.split(',').collect();
                                if parts.len() == 1 {
                                    // 兼容旧格式，默认为不自动检测
                                    self.processes.push(ProcessConfig {
                                        name: trimmed.to_string(),
                                        auto_detect: false,
                                    });
                                } else if parts.len() == 2 {
                                    // 新格式，解析自动检测标志
                                    let name = parts[0].trim().to_string();
                                    let auto_detect = parts[1].trim() == "1";
                                    self.processes.push(ProcessConfig {
                                        name,
                                        auto_detect,
                                    });
                                }
                            }
                        }
                        Err(e) => {
                            self.message = format!("读取配置文件行时出错: {}", e);
                            return;
                        }
                    }
                }

                if self.processes.is_empty() {
                    self.message = "配置文件为空".to_string();
                } else {
                    self.message = format!("成功加载 {} 个进程", self.processes.len());
                }
            }
            Err(e) => {
                self.message = format!("无法打开配置文件: {}", e);
            }
        }
    }

    fn save_config_file(&mut self) {
        match OpenOptions::new()
            .write(true)
            .truncate(true)
            .create(true)
            .open("config.txt")
        {
            Ok(mut file) => {
                for process in &self.processes {
                    // 写入新格式: 进程名.exe,标志位
                    let flag = if process.auto_detect { "1" } else { "0" };
                    // 确保使用UTF-8编码写入
                    if writeln!(file, "{},{}", process.name, flag).is_err() {
                        self.message = "保存配置文件失败".to_string();
                        return;
                    }
                }
                self.message = format!("成功保存 {} 个进程", self.processes.len());
            }
            Err(e) => {
                self.message = format!("无法保存配置文件: {}", e);
            }
        }
    }

    fn clean_processes(&mut self) {
        let mut log_content = Vec::new();
        // 使用封装的时间格式化函数
        let time_str = Self::format_current_time();
        log_content.push(format!("清理时间: {}", time_str));

        // 添加管理员权限检测提示
        log_content.push("注意: 请确保以管理员身份运行此程序以获得最佳效果。".to_string());

        for process in &self.processes {
            // 处理进程名，支持大小写不敏感的匹配
            let process_base_name = process.name.trim();
            let process_name = if process_base_name.to_lowercase().ends_with(".exe") {
                process_base_name.to_string()
            } else {
                format!("{}.exe", process_base_name)
            };

            log_content.push(format!("处理进程: {}, 自动检测: {}", process_name, process.auto_detect));

            // 使用Windows API直接终止进程，避免调用cmd
            let killed = self.kill_process_by_name(&process_name);

            if killed {
                log_content.push(format!("成功终止进程: {}", process_name));
            } else {
                // 尝试宽松匹配（使用进程名的一部分）
                let process_short_name = process_base_name
                    .split('.')
                    .next()
                    .unwrap_or(process_base_name);
                log_content.push(format!("尝试使用短名称匹配: {}", process_short_name));
                
                let loose_killed = self.kill_process_by_partial_name(process_short_name);
                if loose_killed {
                    log_content.push(format!("使用宽松匹配成功终止进程: {}", process_short_name));
                } else {
                    log_content.push("宽松匹配也失败，进程可能不在运行中或需要更高权限。".to_string());
                }
            }
        }

        // 写入日志
        let computer_name = Self::get_computer_name();
        let log_file_name = format!("{}_log.txt", computer_name);
        if let Ok(mut file) = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&log_file_name)
        {
            for line in &log_content {
                writeln!(file, "{}", line).ok();
            }
        }

        self.message = format!("进程清理完成，详情请查看{}", log_file_name);
    }

    // 使用Windows API根据进程名精确终止进程
    fn kill_process_by_name(&self, process_name: &str) -> bool {
        // 创建进程快照
        let h_snapshot = unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
        };
        
        if h_snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        
        // 设置PROCESSENTRY32结构体的大小
        let mut pe: PROCESSENTRY32W = unsafe {
            std::mem::zeroed()
        };
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as DWORD;
        
        // 枚举第一个进程
        let mut result = false;
        if unsafe { Process32FirstW(h_snapshot, &mut pe) } == TRUE {
            loop {
                // 比较进程名
                let current_process_name = unsafe {
                    let len = (0..).take_while(|&i| pe.szExeFile[i] != 0).count();
                    WideString::from_ptr(pe.szExeFile.as_ptr(), len)
                };

                let current_name = current_process_name.to_string_lossy();
                if current_name == process_name {
                    // 检查是否应该终止该进程
                    if self.should_kill_process(pe.th32ProcessID as u32) {
                        // 打开进程
                        let h_process =
                            unsafe { OpenProcess(PROCESS_TERMINATE, FALSE, pe.th32ProcessID) };

                        if !h_process.is_null() {
                            // 终止进程
                            result = unsafe { TerminateProcess(h_process, 0) } == TRUE;
                            unsafe { CloseHandle(h_process) };
                        }
                    }
                }

                // 枚举下一个进程
                if unsafe { Process32NextW(h_snapshot, &mut pe) } != TRUE {
                    break;
                }
            }
        }

        // 关闭快照句柄
        unsafe {
            CloseHandle(h_snapshot);
        }
        result
    }

    // 使用Windows API根据进程名部分匹配终止进程
    fn kill_process_by_partial_name(&self, partial_name: &str) -> bool {
        // 创建进程快照
        let h_snapshot = unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
        };
        
        if h_snapshot == INVALID_HANDLE_VALUE {
            return false;
        }
        
        // 设置PROCESSENTRY32结构体的大小
        let mut pe: PROCESSENTRY32W = unsafe {
            std::mem::zeroed()
        };
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as DWORD;
        
        // 枚举第一个进程
        let mut result = false;
        if unsafe { Process32FirstW(h_snapshot, &mut pe) } == TRUE {
            loop {
                // 比较进程名
                let current_process_name = unsafe {
                    let len = (0..).take_while(|&i| pe.szExeFile[i] != 0).count();
                    WideString::from_ptr(pe.szExeFile.as_ptr(), len)
                };

                let current_name = current_process_name.to_string_lossy();
                if current_name
                    .to_lowercase()
                    .contains(&partial_name.to_lowercase())
                {
                    // 检查是否应该终止该进程
                    if self.should_kill_process(pe.th32ProcessID as u32) {
                        // 打开进程
                        let h_process = unsafe {
                            OpenProcess(PROCESS_TERMINATE, FALSE, pe.th32ProcessID)
                        };

                        if !h_process.is_null() {
                            // 终止进程
                            if unsafe { TerminateProcess(h_process, 0) } == TRUE {
                                result = true;
                            }
                            unsafe { CloseHandle(h_process) };
                        }
                    }
                }

                // 枚举下一个进程
                if unsafe { Process32NextW(h_snapshot, &mut pe) } != TRUE {
                    break;
                }
            }
        }

        // 关闭快照句柄
        unsafe {
            CloseHandle(h_snapshot);
        }
        result
    }

    // 根据PID获取进程的所有窗口信息
    fn get_process_windows(&self, pid: u32) -> Vec<ProcessWindowInfo> {
        let mut windows = Vec::new();
        
        // 定义回调函数类型
        unsafe extern "system" fn enum_windows_callback(hwnd: HWND, lparam: isize) -> i32 {
            let windows_ptr = lparam as *mut Vec<ProcessWindowInfo>;
            let mut window_pid: DWORD = 0;
            
            // 获取窗口所属进程的PID
            unsafe { GetWindowThreadProcessId(hwnd, &mut window_pid as *mut DWORD) };
            
            // 获取窗口矩形
            let mut rect: RECT = unsafe { std::mem::zeroed() };
            unsafe { GetWindowRect(hwnd, &mut rect as *mut RECT) };
            
            // 计算窗口大小
            let width = rect.right - rect.left;
            let height = rect.bottom - rect.top;
            
            // 检查窗口是否可见
            let visible = unsafe { IsWindowVisible(hwnd) } != 0;
            
            // 添加到窗口列表
            unsafe {
                (*windows_ptr).push(ProcessWindowInfo {
                    pid: window_pid as u32,
                    hwnd,
                    width,
                    height,
                    visible,
                });
            };
            
            1 // 继续枚举
        }
        
        unsafe {
            EnumWindows(Some(enum_windows_callback), &mut windows as *mut _ as isize);
        }
        
        // 过滤出指定PID的窗口
        windows.into_iter().filter(|w: &ProcessWindowInfo| w.pid == pid).collect()
    }
    
  
    
    // 根据PID终止进程
    fn kill_process_by_pid(&self, pid: u32) -> bool {
        // 打开进程
        let h_process = unsafe {
            OpenProcess(PROCESS_TERMINATE, FALSE, pid)
        };
        
        if h_process.is_null() {
            return false;
        }
        
        // 终止进程
        let result = unsafe { TerminateProcess(h_process, 0) } == TRUE;
        
        // 关闭进程句柄
        unsafe {
            CloseHandle(h_process);
        }
        
        result
    }
    
    // 根据PID获取父进程PID
    fn get_parent_process_id(&self, pid: u32) -> Option<u32> {
        // 创建进程快照
        let h_snapshot = unsafe {
            CreateToolhelp32Snapshot(TH32CS_SNAPPROCESS, 0)
        };
        
        if h_snapshot == INVALID_HANDLE_VALUE {
            return None;
        }
        
        // 设置PROCESSENTRY32结构体大小
        let mut pe: PROCESSENTRY32W = unsafe {
            std::mem::zeroed()
        };
        pe.dwSize = std::mem::size_of::<PROCESSENTRY32W>() as DWORD;
        
        // 遍历进程列表查找父进程
        if unsafe { Process32FirstW(h_snapshot, &mut pe) } == TRUE {
            loop {
                if pe.th32ProcessID == pid {
                    // 找到目标进程，返回其父进程PID
                    let parent_pid = pe.th32ParentProcessID as u32;
                    unsafe {
                        CloseHandle(h_snapshot);
                    }
                    return Some(parent_pid);
                }
                
                // 枚举下一个进程
                if unsafe { Process32NextW(h_snapshot, &mut pe) } != TRUE {
                    break;
                }
            }
        }
        
        // 关闭快照句柄
        unsafe {
            CloseHandle(h_snapshot);
        }
        
        None
    }
    
    // 检查进程是否有可见窗口
    fn has_visible_window(&self, pid: u32) -> bool {
        let windows = self.get_process_windows(pid);
        
        // 检查是否有任何可见窗口
        for window in windows {
            if window.width > 10 && window.height > 10 && window.visible {
                return true;
            }
        }
        
        false
    }
    
    // 递归检查所有祖先进程是否有可见窗口
    fn any_ancestor_has_visible_window(&self, pid: u32) -> bool {
        // 获取父进程PID
        if let Some(parent_pid) = self.get_parent_process_id(pid) {
            // 如果父进程PID为0，说明已经到达根进程，结束递归
            if parent_pid == 0 {
                return false;
            }
            
            // 检查父进程是否有可见窗口
            if self.has_visible_window(parent_pid) {
                return true;
            }
            
            // 递归检查祖父进程
            return self.any_ancestor_has_visible_window(parent_pid);
        }
        
        // 没有父进程，返回false
        false
    }
    
    // 判断是否应该终止进程
    fn should_kill_process(&self, pid: u32) -> bool {
        // 1. 检查目标进程是否有可见窗口
        if self.has_visible_window(pid) {
            return false;
        }
        
        // 2. 递归检查所有祖先进程是否有可见窗口
        if self.any_ancestor_has_visible_window(pid) {
            return false;
        }
        
        // 3. 目标进程和所有祖先进程都没有可见窗口，允许终止
        true
    }
    
    // 封装时间格式化功能，返回当前时间的字符串表示
    fn format_current_time() -> String {
        let now = SystemTime::now();
        
        // 计算自UNIX_EPOCH以来的秒数
        if let Ok(duration) = now.duration_since(UNIX_EPOCH) {
            let secs = duration.as_secs();
            
            // 计算年、月、日、时、分、秒
            // 基于UNIX_EPOCH（1970-01-01）计算当前日期
            let total_days = secs / 86400;
            
            // 计算年份和剩余天数
            let mut year = 1970;
            let mut remaining_days = total_days;
            
            // 计算完整年份
            loop {
                let days_in_year = if Self::is_leap_year(year) {
                    366
                } else {
                    365
                };
                
                if remaining_days < days_in_year {
                    break;
                }
                
                remaining_days -= days_in_year;
                year += 1;
            }
            
            // 计算月份和日期
            let (month, day) = Self::calculate_month_day(year, remaining_days);
            
            // 计算时分秒
            let hours = (secs % 86400) / 3600;
            let minutes = (secs % 3600) / 60;
            let seconds = secs % 60;
            
            // 格式化时间字符串
            format!("{}-{:02}-{:02} {:02}:{:02}:{:02}", year, month, day, hours, minutes, seconds)
        } else {
            "时间获取失败".to_string()
        }
    }
    
    // 判断是否为闰年
    fn is_leap_year(year: u64) -> bool {
        (year.is_multiple_of(4) && !year.is_multiple_of(100)) || year.is_multiple_of(400)
    }
    
    // 根据年份和天数计算月份和日期
    fn calculate_month_day(year: u64, day_of_year: u64) -> (u64, u64) {
        let days_in_month = if Self::is_leap_year(year) {
            [31, 29, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
        } else {
            [31, 28, 31, 30, 31, 30, 31, 31, 30, 31, 30, 31]
        };
        
        let mut month = 1;
        let mut remaining_days = day_of_year + 1; // 天数从1开始
        
        for &days in days_in_month.iter() {
            if remaining_days <= days {
                break;
            }
            remaining_days -= days;
            month += 1;
        }
        
        (month, remaining_days)
    }
    
    // 自动检测并终止无效进程
    fn auto_detect_and_kill(&self) {
        let mut log_content = Vec::new();
        
        // 记录时间
        let time_str = Self::format_current_time();
        log_content.push(format!("自动检测时间: {}", time_str));
        
        // 获取系统进程列表
        let system_processes = self.get_system_processes();
        
        // 遍历所有配置的进程
        for config in &self.processes {
            // 只处理启用自动检测的进程
            if !config.auto_detect {
                continue;
            }
            
            log_content.push(format!("正在自动检测进程: {}", config.name));
            
            // 处理进程名，确保包含.exe后缀
            let process_base_name = config.name.trim();
            let process_name = if process_base_name.to_lowercase().ends_with(".exe") {
                process_base_name.to_string()
            } else {
                format!("{}.exe", process_base_name)
            };
            
            // 收集所有匹配的进程实例（仅存储PID）
            let mut matching_processes = Vec::new();
            for process in &system_processes {
                if process.name.to_lowercase() == process_name.to_lowercase() {
                    matching_processes.push(process.pid);
                }
            }
            
            if matching_processes.is_empty() {
                log_content.push(format!("未找到进程 {} 的实例\n", process_name));
                continue;
            }
            
            // 检查哪些实例应该被终止
            let mut should_terminate_instances = Vec::new();
            for &pid in &matching_processes {
                if self.should_kill_process(pid) {
                    should_terminate_instances.push(pid);
                }
            }
            
            if should_terminate_instances.is_empty() {
                // 没有实例需要终止
                log_content.push(format!("进程 {} 没有需要终止的实例，跳过终止\n", process_name));
            } else {
                // 有实例需要终止
                log_content.push(format!("进程 {} 有 {} 个实例需要终止，正在执行...\n", process_name, should_terminate_instances.len()));
                
                for pid in should_terminate_instances {
                    log_content.push(format!("正在终止进程 {} (PID: {})...", process_name, pid));
                    
                    if self.kill_process_by_pid(pid) {
                        log_content.push(format!("成功终止进程 {} (PID: {})\n", process_name, pid));
                    } else {
                        log_content.push(format!("终止进程 {} (PID: {}) 失败\n", process_name, pid));
                    }
                }
            }
        }
        
        // 检查日志文件大小，超过1MB则清理
        let computer_name = Self::get_computer_name();
        let log_file_name = format!("{}_auto_detect_log.txt", computer_name);
        let max_size = 1024 * 1024; // 1MB
        
        // 检查文件大小并在需要时清理
        if let Ok(metadata) = std::fs::metadata(&log_file_name)
            && metadata.len() > max_size {
            // 截断文件
            if let Ok(mut file) = OpenOptions::new()
                .write(true)
                .truncate(true)
                .open(&log_file_name) {
                // 写入清理标记
                writeln!(file, "日志已清理 - {}", Self::format_current_time()).ok();
            }
        }
        
        // 写入新日志
        if let Ok(mut file) = OpenOptions::new()
            .append(true)
            .create(true)
            .open(&log_file_name)
        {
            for line in log_content {
                writeln!(file, "{}", line).ok();
            }
        }
    }
}