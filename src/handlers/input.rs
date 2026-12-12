use std::{os::unix::io::OwnedFd, time::Instant};

use smithay::{
    backend::input::{
        AbsolutePositionEvent, Axis, AxisSource, ButtonState, Event, InputBackend, InputEvent,
        KeyState, KeyboardKeyEvent, PointerAxisEvent, PointerButtonEvent, PointerMotionEvent,
    },
    delegate_data_control, delegate_data_device, delegate_ext_data_control,
    delegate_primary_selection, delegate_seat,
    input::{
        keyboard::{keysyms, FilterResult},
        pointer::{AxisFrame, ButtonEvent, CursorImageStatus, MotionEvent, RelativeMotionEvent},
        Seat, SeatHandler, SeatState,
    },
    reexports::wayland_server::{protocol::wl_surface::WlSurface, Resource},
    utils::{Logical, Point, Rectangle, SERIAL_COUNTER},
    wayland::{
        seat::WaylandFocus,
        selection::{
            data_device::{
                set_data_device_focus, ClientDndGrabHandler, DataDeviceHandler, DataDeviceState,
                ServerDndGrabHandler,
            },
            ext_data_control::{
                DataControlHandler as ExtDataControlHandler, DataControlState as ExtDataControlState,
            },
            primary_selection::{
                set_primary_focus, PrimarySelectionHandler, PrimarySelectionState,
            },
            wlr_data_control::{
                DataControlHandler as WlrDataControlHandler, DataControlState as WlrDataControlState,
            },
            SelectionHandler, SelectionSource, SelectionTarget,
        },
    },
};

use crate::{
    grabs::SnapZone,
    handlers::xdg_shell::{start_move_grab, start_resize_grab},
    shell_ui::{ActivePopup, ContextTarget, UiAction},
    state::{
        Direction, FocusTarget, MouseMotionFilterState, PointerLockMode, VeloxSelectionData,
        VeloxState, NUM_WORKSPACES,
    },
    system_ctrl::SysCommand,
};

const BTN_LEFT: u32 = 0x110;
const BTN_RIGHT: u32 = 0x111;

impl SeatHandler for VeloxState {
    type KeyboardFocus = FocusTarget;
    type PointerFocus = FocusTarget;
    type TouchFocus = WlSurface;

    fn seat_state(&mut self) -> &mut SeatState<Self> {
        &mut self.seat_state
    }

    fn focus_changed(&mut self, seat: &Seat<Self>, focused: Option<&FocusTarget>) {
        let dh = &self.display_handle;
        let client = focused
            .and_then(|f| f.wl_surface())
            .and_then(|s| dh.get_client(s.id()).ok());
        set_data_device_focus(dh, seat, client.clone());
        set_primary_focus(dh, seat, client);
    }

    fn cursor_image(&mut self, _seat: &Seat<Self>, image: CursorImageStatus) {
        self.cursor_status = image;
        self.cursor_dirty = true;
    }
}

impl SelectionHandler for VeloxState {
    type SelectionUserData = VeloxSelectionData;

    fn new_selection(
        &mut self,
        ty: SelectionTarget,
        source: Option<SelectionSource>,
        _seat: Seat<Self>,
    ) {
        if let Some(xwm) = self.xwm.as_mut() {
            if let Err(err) = xwm.new_selection(ty, source.map(|s| s.mime_types())) {
                tracing::debug!(?err, ?ty, "Failed forwarding Wayland selection to X11Wm");
            }
        }
    }

    fn send_selection(
        &mut self,
        ty: SelectionTarget,
        mime_type: String,
        fd: OwnedFd,
        _seat: Seat<Self>,
        user_data: &Self::SelectionUserData,
    ) {
        match user_data {
            VeloxSelectionData::X11 => {
                self.pending_x11_selections.push((ty, mime_type, fd));
            }
            VeloxSelectionData::ServerBuffer(id) => match ty {
                SelectionTarget::Clipboard => self.server_clipboard.write_to_fd_async(*id, fd),
                SelectionTarget::Primary => self.server_primary.write_to_fd_async(*id, fd),
            },
        }
    }
}

impl DataDeviceHandler for VeloxState {
    fn data_device_state(&self) -> &DataDeviceState {
        &self.data_device_state
    }
}

impl PrimarySelectionHandler for VeloxState {
    fn primary_selection_state(&self) -> &PrimarySelectionState {
        &self.primary_selection_state
    }
}

impl WlrDataControlHandler for VeloxState {
    fn data_control_state(&self) -> &WlrDataControlState {
        &self.data_control_state
    }
}

impl ExtDataControlHandler for VeloxState {
    fn data_control_state(&self) -> &ExtDataControlState {
        &self.ext_data_control_state
    }
}

impl ClientDndGrabHandler for VeloxState {}
impl ServerDndGrabHandler for VeloxState {
    fn send(&mut self, _mime_type: String, _fd: OwnedFd, _seat: Seat<Self>) {}
}

delegate_seat!(VeloxState);
delegate_data_device!(VeloxState);
delegate_primary_selection!(VeloxState);
delegate_data_control!(VeloxState);
delegate_ext_data_control!(VeloxState);

#[derive(Debug)]
enum KeyAction {
    SpawnTerminal,
    LaunchFiles,
    LaunchSettings,
    ToggleStartMenu,
    ToggleAudioMixer,
    ToggleActiveApps,
    ToggleCalendar,
    ToggleQuickSettings,
    ToggleTaskView,
    TogglePowerMenu,
    LockScreen,
    ToggleNotifications,
    SeamlessReload,
    ShowDesktop,
    CloseFocused,
    ToggleFloating,
    ToggleAlwaysOnTop,
    ToggleFullscreen,
    ExpandMaximize,
    ShrinkOrMinimize,
    SnapHalf(SnapZone),
    StepAltTab { forward: bool },
    CommitAltTab,
    FocusDir(Direction),
    SwapDir(Direction),
    SwitchWorkspace(usize),
    StepWorkspace(i32),
    MoveToWorkspace(usize),
    MoveNextMonitor,
    CycleKeyboardLayout,
    CancelActiveDrag,
    Quit,
    VolumeUp,
    VolumeDown,
    VolumeMute,
    PopupEscape,
    PopupBackspace,
    PopupEnter,
    PopupUp,
    PopupDown,
    PopupChar(String),
    LockBackspace,
    LockEnter,
    LockEscape,
    LockChar(String),
    LockIgnore,
}

pub fn process_input_event<B: InputBackend>(state: &mut VeloxState, event: InputEvent<B>) {
    match event {
        InputEvent::Keyboard { event } => {
            state.wake_from_user_input();
            state.needs_redraw = true;
            let serial = SERIAL_COUNTER.next_serial();
            let time = EventTime::from_micros(event.time()).millis();
            let keyboard = state.keyboard.clone();
            let keycode = event.key_code();
            let key_state = event.state();
            let screen_locked = state.screen_locked;
            let popup_open = state.ui.is_popup_open();
            let start_menu_open = state.ui.active_popup == ActivePopup::StartMenu;
            let notif_reply_open = state.ui.active_popup == ActivePopup::Notifications
                && state.ui.notif_reply_target.is_some();
            let wifi_pw_open = state.ui.active_popup == ActivePopup::NetworkBt
                && state.ui.wifi_password_target.is_some();
            let bt_pin_open = state.ui.active_popup == ActivePopup::Bluetooth
                && state.sys_snap.bt_pairing_prompt.is_some();
            let reload_confirm_open = matches!(state.ui.active_popup, ActivePopup::ReloadConfirm { .. });
            let alt_tab_open = state.ui.is_alt_tab_open();
            let taskbar_locked = state.is_taskbar_locked();
            let win_shortcuts = state.config.windows_shortcuts;
            let kb_layout = state.config.kb_layout.clone();
            let custom_shortcuts = state.config.custom_shortcuts.clone();
            let multi_kb_layouts = state.config.active_kb_layout_list().len() > 1;
            let drag_cancel_ready = state.is_pointer_grabbed() && state.active_move_backup.is_some();

            let (filter_result, mods_changed) = keyboard.input_intercept::<FilterResult<KeyAction>, _>(
                state,
                keycode,
                key_state,
                |st, modifiers, handle| {
                    let sym = handle.modified_sym();
                    let raw = sym.raw();
                    let utf8_str = xkbcommon::xkb::keysym_to_utf8(sym);
                    let utf8 = if utf8_str.is_empty() {
                        None
                    } else {
                        Some(utf8_str)
                    };
                    let is_level3_or_diacritic = modifiers.iso_level3_shift
                        || crate::keyboard::is_non_ascii_or_diacritic_sym(
                            sym.key_char(),
                            utf8.as_deref(),
                        )
                        || matches!(
                            raw,
                            keysyms::KEY_ISO_Level3_Shift
                                | keysyms::KEY_ISO_Level3_Latch
                                | keysyms::KEY_ISO_Level3_Lock
                                | keysyms::KEY_ISO_Level5_Shift
                        );
                    if screen_locked {
                        if key_state == KeyState::Released {
                            return FilterResult::Intercept(KeyAction::LockIgnore);
                        }
                        return match raw {
                            keysyms::KEY_BackSpace => {
                                FilterResult::Intercept(KeyAction::LockBackspace)
                            }
                            keysyms::KEY_Return | keysyms::KEY_KP_Enter => {
                                FilterResult::Intercept(KeyAction::LockEnter)
                            }
                            keysyms::KEY_Escape => FilterResult::Intercept(KeyAction::LockEscape),
                            _ => {
                                if let Some(txt) = extract_typed_text_from_key(
                                    &kb_layout,
                                    modifiers,
                                    sym.key_char(),
                                    utf8.as_deref(),
                                ) {
                                    return FilterResult::Intercept(KeyAction::LockChar(txt));
                                }
                                FilterResult::Intercept(KeyAction::LockIgnore)
                            }
                        };
                    }
                    let is_super_key = matches!(raw, keysyms::KEY_Super_L | keysyms::KEY_Super_R);
                    let is_alt_key = matches!(
                        raw,
                        keysyms::KEY_Alt_L
                            | keysyms::KEY_Alt_R
                            | keysyms::KEY_Meta_L
                            | keysyms::KEY_Meta_R
                    );

                    if key_state == KeyState::Released {
                        if alt_tab_open && (is_alt_key || is_super_key) {
                            st.super_only_pressed = false;
                            return FilterResult::Intercept(KeyAction::CommitAltTab);
                        }
                        if win_shortcuts && is_super_key && st.super_only_pressed {
                            st.super_only_pressed = false;
                            if !taskbar_locked {
                                return FilterResult::Intercept(KeyAction::ToggleStartMenu);
                            }
                            return FilterResult::Forward;
                        }
                        if is_super_key {
                            st.super_only_pressed = false;
                        }
                        return FilterResult::Forward;
                    }

                    // Track clean Super-key tap (opening Start Menu on release if no chorded key pressed).
                    if is_super_key {
                        if !modifiers.ctrl && !modifiers.alt && !modifiers.shift {
                            st.super_only_pressed = true;
                        } else {
                            st.super_only_pressed = false;
                        }
                        return FilterResult::Forward;
                    }
                    st.super_only_pressed = false;

                    match raw {
                        keysyms::KEY_XF86AudioRaiseVolume => {
                            return FilterResult::Intercept(KeyAction::VolumeUp)
                        }
                        keysyms::KEY_XF86AudioLowerVolume => {
                            return FilterResult::Intercept(KeyAction::VolumeDown)
                        }
                        keysyms::KEY_XF86AudioMute => {
                            return FilterResult::Intercept(KeyAction::VolumeMute)
                        }
                        _ => {}
                    }

                    if !custom_shortcuts.is_empty() {
                        let pressed = crate::config::ParsedShortcut {
                            ctrl: modifiers.ctrl,
                            alt: modifiers.alt,
                            shift: modifiers.shift,
                            super_key: modifiers.logo,
                            key: crate::config::normalize_shortcut_key_name(
                                &xkbcommon::xkb::keysym_get_name(sym),
                            ),
                        };
                        for (id, combo) in &custom_shortcuts {
                            if crate::config::parse_shortcut_combo(combo).as_ref() == Some(&pressed) {
                                if let Some(act) = shortcut_id_to_action(id) {
                                    return FilterResult::Intercept(act);
                                }
                            }
                        }
                        // A default combo whose action was rebound/disabled is released to the app.
                        for spec in crate::config::SHORTCUT_CATALOG {
                            if custom_shortcuts.contains_key(spec.id)
                                && crate::config::parse_shortcut_combo(spec.default_combo).as_ref()
                                    == Some(&pressed)
                            {
                                return FilterResult::Forward;
                            }
                        }
                    }

                    // Never intercept Level-3 / AltGr / diacritic characters (e.g. Polish ą,ć,ę,ł,ń,ó,ś,ź,ż) as WM shortcuts.
                    if is_level3_or_diacritic && !modifiers.logo {
                        if popup_open && (start_menu_open || notif_reply_open || wifi_pw_open) {
                            if let Some(txt) = extract_typed_text_from_key(
                                &kb_layout,
                                modifiers,
                                sym.key_char(),
                                utf8.as_deref(),
                            ) {
                                return FilterResult::Intercept(KeyAction::PopupChar(txt));
                            }
                        }
                        return FilterResult::Forward;
                    }

                    // Standard Windows Ctrl+Shift+Esc (Process / Active Apps) & Alt+F4 (Close Window)
                    if win_shortcuts && modifiers.ctrl && modifiers.shift && raw == keysyms::KEY_Escape {
                        return FilterResult::Intercept(KeyAction::ToggleActiveApps);
                    }
                    if win_shortcuts && modifiers.ctrl && !modifiers.logo && !modifiers.alt && raw == keysyms::KEY_Escape {
                        return FilterResult::Intercept(KeyAction::ToggleStartMenu);
                    }
                    if win_shortcuts && modifiers.alt && !modifiers.logo && raw == keysyms::KEY_F4 {
                        return FilterResult::Intercept(KeyAction::CloseFocused);
                    }
                    // Windows Alt+Tab / Alt+Shift+Tab live switcher (always keep separate from Win+Tab TaskView)
                    let is_tab_key = matches!(raw, keysyms::KEY_Tab | keysyms::KEY_ISO_Left_Tab)
                        || handle.raw_syms().iter().any(|s| s.raw() == keysyms::KEY_Tab);
                    if modifiers.alt && !modifiers.logo && is_tab_key {
                        return FilterResult::Intercept(KeyAction::StepAltTab {
                            forward: !modifiers.shift && raw != keysyms::KEY_ISO_Left_Tab,
                        });
                    }

                    // Ctrl + Win + Left/Right -> Prev/Next Virtual Desktop; Win+Ctrl+Shift+R -> Seamless Live Reload
                    if modifiers.logo && modifiers.ctrl && modifiers.shift && matches!(raw, keysyms::KEY_r | keysyms::KEY_R) {
                        return FilterResult::Intercept(KeyAction::SeamlessReload);
                    }
                    if modifiers.logo && modifiers.ctrl && matches!(raw, keysyms::KEY_space) {
                        return FilterResult::Intercept(KeyAction::CycleKeyboardLayout);
                    }
                    if win_shortcuts && modifiers.logo && modifiers.ctrl && !modifiers.alt {
                        match raw {
                            keysyms::KEY_Left => return FilterResult::Intercept(KeyAction::StepWorkspace(-1)),
                            keysyms::KEY_Right => return FilterResult::Intercept(KeyAction::StepWorkspace(1)),
                            _ => {}
                        }
                    }

                    // When windows_shortcuts is enabled, only Super (Win) triggers WM chords so Alt/AltGr stays 100% clean for apps and diacritics.
                    let wm_mod_active = if win_shortcuts {
                        modifiers.logo
                    } else {
                        modifiers.logo || (modifiers.alt && !modifiers.ctrl)
                    };

                    if wm_mod_active {
                        if raw == keysyms::KEY_Tab && modifiers.logo {
                            if win_shortcuts {
                                return FilterResult::Intercept(KeyAction::ToggleTaskView);
                            }
                            return FilterResult::Intercept(KeyAction::StepAltTab {
                                forward: !modifiers.shift,
                            });
                        }

                        if modifiers.shift {
                            match raw {
                                keysyms::KEY_E | keysyms::KEY_e => {
                                    return FilterResult::Intercept(KeyAction::Quit)
                                }
                                keysyms::KEY_M | keysyms::KEY_m => {
                                    return FilterResult::Intercept(KeyAction::MoveNextMonitor)
                                }
                                keysyms::KEY_Left | keysyms::KEY_h | keysyms::KEY_H => {
                                    return FilterResult::Intercept(KeyAction::SwapDir(Direction::Left))
                                }
                                keysyms::KEY_Right | keysyms::KEY_l | keysyms::KEY_L => {
                                    return FilterResult::Intercept(KeyAction::SwapDir(Direction::Right))
                                }
                                keysyms::KEY_Up | keysyms::KEY_k | keysyms::KEY_K => {
                                    return FilterResult::Intercept(KeyAction::SwapDir(Direction::Up))
                                }
                                keysyms::KEY_Down | keysyms::KEY_j | keysyms::KEY_J => {
                                    return FilterResult::Intercept(KeyAction::SwapDir(Direction::Down))
                                }
                                keysyms::KEY_exclam | keysyms::KEY_1 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(0))
                                }
                                keysyms::KEY_at | keysyms::KEY_2 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(1))
                                }
                                keysyms::KEY_numbersign | keysyms::KEY_3 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(2))
                                }
                                keysyms::KEY_dollar | keysyms::KEY_4 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(3))
                                }
                                keysyms::KEY_percent | keysyms::KEY_5 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(4))
                                }
                                keysyms::KEY_asciicircum | keysyms::KEY_6 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(5))
                                }
                                keysyms::KEY_ampersand | keysyms::KEY_7 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(6))
                                }
                                keysyms::KEY_asterisk | keysyms::KEY_8 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(7))
                                }
                                keysyms::KEY_parenleft | keysyms::KEY_9 => {
                                    return FilterResult::Intercept(KeyAction::MoveToWorkspace(8))
                                }
                                _ => {}
                            }
                        }

                        // Windows-compatible Super (Win) productivity chords
                        if win_shortcuts && modifiers.logo && !modifiers.shift {
                            match raw {
                                keysyms::KEY_Left => {
                                    return FilterResult::Intercept(KeyAction::SnapHalf(SnapZone::LeftHalf))
                                }
                                keysyms::KEY_Right => {
                                    return FilterResult::Intercept(KeyAction::SnapHalf(SnapZone::RightHalf))
                                }
                                keysyms::KEY_Up => {
                                    return FilterResult::Intercept(KeyAction::ExpandMaximize)
                                }
                                keysyms::KEY_Down => {
                                    return FilterResult::Intercept(KeyAction::ShrinkOrMinimize)
                                }
                                keysyms::KEY_d | keysyms::KEY_D => {
                                    return FilterResult::Intercept(KeyAction::ShowDesktop)
                                }
                                keysyms::KEY_e | keysyms::KEY_E => {
                                    return FilterResult::Intercept(KeyAction::LaunchFiles)
                                }
                                keysyms::KEY_i | keysyms::KEY_I => {
                                    return FilterResult::Intercept(KeyAction::LaunchSettings)
                                }
                                keysyms::KEY_s | keysyms::KEY_S => {
                                    return FilterResult::Intercept(KeyAction::ToggleStartMenu)
                                }
                                keysyms::KEY_a | keysyms::KEY_A => {
                                    return FilterResult::Intercept(KeyAction::ToggleQuickSettings)
                                }
                                keysyms::KEY_v | keysyms::KEY_V => {
                                    return FilterResult::Intercept(KeyAction::ToggleAudioMixer)
                                }
                                keysyms::KEY_n | keysyms::KEY_N => {
                                    return FilterResult::Intercept(KeyAction::ToggleCalendar)
                                }
                                keysyms::KEY_l | keysyms::KEY_L => {
                                    return FilterResult::Intercept(KeyAction::LockScreen)
                                }
                                keysyms::KEY_x | keysyms::KEY_X => {
                                    return FilterResult::Intercept(KeyAction::TogglePowerMenu)
                                }
                                keysyms::KEY_u | keysyms::KEY_U => {
                                    return FilterResult::Intercept(KeyAction::ToggleNotifications)
                                }
                                keysyms::KEY_t | keysyms::KEY_T => {
                                    return FilterResult::Intercept(KeyAction::ToggleAlwaysOnTop)
                                }
                                _ => {}
                            }
                        }

                        match raw {
                            keysyms::KEY_Return => {
                                return FilterResult::Intercept(KeyAction::SpawnTerminal)
                            }
                            keysyms::KEY_space => {
                                if multi_kb_layouts {
                                    return FilterResult::Intercept(KeyAction::CycleKeyboardLayout);
                                }
                                return FilterResult::Intercept(KeyAction::ToggleStartMenu)
                            }
                            keysyms::KEY_d | keysyms::KEY_D if !win_shortcuts => {
                                return FilterResult::Intercept(KeyAction::ToggleStartMenu)
                            }
                            keysyms::KEY_s | keysyms::KEY_S if !win_shortcuts => {
                                return FilterResult::Intercept(KeyAction::LaunchSettings)
                            }
                            keysyms::KEY_a | keysyms::KEY_A => {
                                return FilterResult::Intercept(KeyAction::ToggleAudioMixer)
                            }
                            keysyms::KEY_b | keysyms::KEY_B => {
                                return FilterResult::Intercept(KeyAction::ToggleActiveApps)
                            }
                            keysyms::KEY_q | keysyms::KEY_Q => {
                                return FilterResult::Intercept(KeyAction::CloseFocused)
                            }
                            keysyms::KEY_f | keysyms::KEY_F => {
                                return FilterResult::Intercept(KeyAction::ToggleFloating)
                            }
                            keysyms::KEY_t | keysyms::KEY_T if modifiers.logo && !modifiers.shift => {
                                return FilterResult::Intercept(KeyAction::ToggleAlwaysOnTop)
                            }
                            keysyms::KEY_m | keysyms::KEY_M => {
                                return FilterResult::Intercept(KeyAction::ToggleFullscreen)
                            }
                            keysyms::KEY_Left | keysyms::KEY_h | keysyms::KEY_H => {
                                return FilterResult::Intercept(KeyAction::FocusDir(Direction::Left))
                            }
                            keysyms::KEY_Right | keysyms::KEY_l | keysyms::KEY_L => {
                                return FilterResult::Intercept(KeyAction::FocusDir(Direction::Right))
                            }
                            keysyms::KEY_Up | keysyms::KEY_k | keysyms::KEY_K => {
                                return FilterResult::Intercept(KeyAction::FocusDir(Direction::Up))
                            }
                            keysyms::KEY_Down | keysyms::KEY_j | keysyms::KEY_J => {
                                return FilterResult::Intercept(KeyAction::FocusDir(Direction::Down))
                            }
                            keysyms::KEY_1 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(0)),
                            keysyms::KEY_2 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(1)),
                            keysyms::KEY_3 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(2)),
                            keysyms::KEY_4 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(3)),
                            keysyms::KEY_5 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(4)),
                            keysyms::KEY_6 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(5)),
                            keysyms::KEY_7 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(6)),
                            keysyms::KEY_8 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(7)),
                            keysyms::KEY_9 => return FilterResult::Intercept(KeyAction::SwitchWorkspace(8)),
                            _ => {}
                        }
                    }

                    if drag_cancel_ready && raw == keysyms::KEY_Escape {
                        return FilterResult::Intercept(KeyAction::CancelActiveDrag);
                    }

                    if popup_open {
                        match raw {
                            keysyms::KEY_Escape => {
                                return FilterResult::Intercept(KeyAction::PopupEscape)
                            }
                            keysyms::KEY_Return | keysyms::KEY_KP_Enter if reload_confirm_open => {
                                return FilterResult::Intercept(KeyAction::PopupEnter)
                            }
                            _ if start_menu_open || notif_reply_open || wifi_pw_open || bt_pin_open => match raw {
                                keysyms::KEY_BackSpace => {
                                    return FilterResult::Intercept(KeyAction::PopupBackspace)
                                }
                                keysyms::KEY_Return | keysyms::KEY_KP_Enter => {
                                    return FilterResult::Intercept(KeyAction::PopupEnter)
                                }
                                keysyms::KEY_Up if start_menu_open => {
                                    return FilterResult::Intercept(KeyAction::PopupUp)
                                }
                                keysyms::KEY_Down if start_menu_open => {
                                    return FilterResult::Intercept(KeyAction::PopupDown)
                                }
                                _ => {
                                    if let Some(txt) = extract_typed_text_from_key(
                                        &kb_layout,
                                        modifiers,
                                        sym.key_char(),
                                        utf8.as_deref(),
                                    ) {
                                        return FilterResult::Intercept(KeyAction::PopupChar(txt));
                                    }
                                    return FilterResult::Intercept(KeyAction::PopupChar(String::new()));
                                }
                            },
                            _ => {}
                        }
                    }

                    FilterResult::Forward
                },
            );

            match filter_result {
                FilterResult::Forward => {
                    update_forwarded_down_key(&mut state.forwarded_down_keys, keycode.raw(), key_state);
                    keyboard.input_forward(state, keycode, key_state, serial, time, mods_changed);
                    if key_state == KeyState::Pressed && !popup_open && !screen_locked {
                        if let Some(win) = state.focused_window() {
                            let now = std::time::Instant::now();
                            let mut m = VeloxState::window_meta_mut(&win);
                            m.last_input_at = Some(now);
                        }
                    }
                }
                FilterResult::Intercept(action) => {
                    // Any key whose Press was forwarded to the client (e.g. Alt in Alt+Tab or Super tap)
                    // must still flush its Release through `input_forward` before focus changes, so Smithay's
                    // `forwarded_pressed_keys` never re-enters XWayland/Wine with a permanently stuck Alt key.
                    if take_forwarded_release(&mut state.forwarded_down_keys, keycode.raw(), key_state) {
                        keyboard.input_forward(state, keycode, key_state, serial, time, mods_changed);
                    }
                    execute_action(state, action);
                }
            }
        }
        InputEvent::PointerMotion { event } => {
            if state
                .ignore_pointer_until
                .is_some_and(|dl| Instant::now() < dl)
            {
                state.mouse_filter.reset_motion();
                return;
            }
            let raw_delta = event.delta();
            let delta_unaccel = event.delta_unaccel();
            let utime = event.time();
            let (cand_dx, cand_dy) = select_mouse_motion_delta(
                state.config.mouse_raw_input,
                state.config.mouse_sensitivity,
                (raw_delta.x, raw_delta.y),
                (delta_unaccel.x, delta_unaccel.y),
            );
            let Some((fdx, fdy)) = filter_relative_mouse_delta(
                &mut state.mouse_filter,
                cand_dx,
                cand_dy,
                utime,
                state.config.mouse_anti_jump,
                state.config.mouse_jump_threshold_px,
            ) else {
                return;
            };
            if state.screen_locked {
                let raw = state.pointer_location + Point::<f64, Logical>::from((fdx, fdy));
                update_locked_cursor(state, raw);
                return;
            }
            if fdx != 0.0 || fdy != 0.0 {
                state.wake_from_user_input();
            }
            let under = resolve_pointer_target_for_motion(state, state.pointer_location);
            state.pointer_relative_motion(
                under,
                &RelativeMotionEvent {
                    delta: (fdx, fdy).into(),
                    delta_unaccel,
                    utime,
                },
            );
            let mut pos = state.pointer_location + Point::<f64, Logical>::from((fdx, fdy));
            pos = match state.pointer_lock_mode() {
                PointerLockMode::Locked => state.pointer_location,
                PointerLockMode::Confined(rect) => clamp_to_rect(pos, rect),
                PointerLockMode::Free => clamp_to_outputs(state, pos),
            };
            handle_pointer_motion(state, pos, EventTime::from_micros(utime).millis());
        }
        InputEvent::PointerMotionAbsolute { event } => {
            if state
                .ignore_pointer_until
                .is_some_and(|dl| Instant::now() < dl)
            {
                return;
            }
            let lock_mode = if state.screen_locked {
                PointerLockMode::Free
            } else {
                state.pointer_lock_mode()
            };
            let output_geo = resolve_absolute_output_geo(state, &lock_mode);

            let mut pos = if let Some(geo) = output_geo {
                event.position_transformed(geo.size) + geo.loc.to_f64()
            } else {
                let raw = event.position();
                (raw.x, raw.y).into()
            };
            if state.screen_locked {
                update_locked_cursor(state, pos);
                return;
            }
            pos = match lock_mode {
                PointerLockMode::Locked => state.pointer_location,
                PointerLockMode::Confined(rect) => clamp_to_rect(pos, rect),
                PointerLockMode::Free => clamp_to_outputs(state, pos),
            };

            handle_pointer_motion(state, pos, EventTime::from_micros(event.time()).millis());
        }
        InputEvent::PointerButton { event } => {
            state.wake_from_user_input();
            state.needs_redraw = true;
            if state.screen_locked {
                return;
            }
            let serial = SERIAL_COUNTER.next_serial();
            let button = event.button_code();
            let button_state = event.state();
            let time = EventTime::from_micros(event.time()).millis();
            let pos = state.pointer_location;
            state.pointer_button_down = button_state == ButtonState::Pressed;
            if button_state == ButtonState::Pressed {
                state.popups.cleanup();
            }

            if button_state == ButtonState::Released
                && button == BTN_LEFT
                && state.ui.is_dragging_slider()
            {
                state.ui.end_slider_drag();
                state.persist_hardware_if_dirty();
                return;
            }
            if button_state == ButtonState::Released
                && button == BTN_LEFT
                && state.ui.is_dragging_taskbar_tile()
            {
                if let Some((tile_id, target_visible_idx)) = state.ui.end_taskbar_tile_drag() {
                    let visible = state.config.effective_taskbar_tiles();
                    let full_order = state.config.all_taskbar_tiles_ordered();
                    let target_full_idx = visible
                        .get(target_visible_idx)
                        .and_then(|target_id| full_order.iter().position(|(id, _)| id == target_id))
                        .unwrap_or(target_visible_idx);
                    if state.config.move_taskbar_tile_to_index(&tile_id, target_full_idx) {
                        state.save_config_with_feedback();
                    }
                }
                state.needs_redraw = true;
                return;
            }
            if button_state == ButtonState::Released
                && button == BTN_LEFT
                && state.ui.is_handling_app_tile_press_or_drag()
            {
                if let Some(ws_idx) = state.ui.finish_app_tile_press_or_drag() {
                    state.execute_ui_action(UiAction::FocusWindow(ws_idx));
                }
                state.needs_redraw = true;
                return;
            }

            // Block accidental switching or cursor clicks outside active fullscreen/confined game until Alt+Tab or freeze.
            let fs_game_locked = state.is_focused_fullscreen_game_active();
            let pointer_confined =
                fs_game_locked || !matches!(state.pointer_lock_mode(), PointerLockMode::Free);
            if !pointer_confined
                && !state.is_pointer_grabbed()
                && (state.ui.captures_pointer(pos) || state.ui.is_popup_open())
            {
                if button_state == ButtonState::Pressed {
                    if state.ui.panel_hit_at_panel_geo(pos).is_some() {
                        state.ui.last_popup_panel_geo = state
                            .output_at_point(pos)
                            .and_then(|o| state.active_space().output_geometry(&o));
                    }
                    let right = button == BTN_RIGHT;
                    if let Some(action) = state.ui.click_at(pos, right) {
                        if !right && !state.ui.is_popup_open() {
                            if let UiAction::FocusWindow(ws_idx) = action {
                                state.ui.begin_app_tile_press(ws_idx, pos);
                                state.needs_redraw = true;
                                return;
                            }
                        }
                        state.execute_ui_action(action);
                        return;
                    }
                }
                if state.ui.captures_pointer(pos) {
                    return;
                }
            }

            let keyboard = state.keyboard.clone();
            let mod_held = keyboard.modifier_state().logo || keyboard.modifier_state().alt;
            let shift_held = keyboard.modifier_state().shift;

            // Only route focus / WM drags when no pointer grab (like a terminal popup grab) or game lock is active;
            // when a confined fullscreen game is active without Locked 3D aim, still allow clicking visible
            // modal/webview/override-redirect dialogs stacked above the game to move keyboard focus into them.
            if !state.is_pointer_grabbed() && button_state == ButtonState::Pressed {
                if !pointer_confined {
                    if let Some((window, win_idx)) = state.window_under_point(pos) {
                        if VeloxState::window_meta(&window).override_redirect {
                            if let Some(x11) = window.x11_surface() {
                                state.focus_override_redirect_x11(x11);
                            }
                        } else {
                            state.focus_window(Some(window.clone()));
                        }

                        if mod_held && button == BTN_LEFT {
                            start_move_grab(state, window, serial, button);
                            return;
                        }
                        if mod_held && button == BTN_RIGHT {
                            start_resize_grab(state, window, serial, button);
                            return;
                        }
                        if VeloxState::meta_is_minimal_active(
                            &VeloxState::window_meta(&window),
                            state.config.minimal_view_enabled,
                        ) {
                            if button == BTN_RIGHT {
                                if let Some(idx) = win_idx {
                                    let p = pos.to_i32_round();
                                    state.execute_ui_action(UiAction::OpenContextMenu {
                                        target: ContextTarget::TaskbarWindow(idx),
                                        pos: (p.x, p.y),
                                    });
                                }
                                return;
                            }
                            if button == BTN_LEFT
                                && state.register_minimal_click_should_expand(&window)
                            {
                                state.expand_from_minimal_view(&window);
                            }
                            return;
                        }
                        if !mod_held
                            && !shift_held
                            && button == BTN_RIGHT
                            && state.is_builtin_menu_terminal(&window)
                        {
                            state.last_terminal_right_click = Some((window, pos));
                            let p = pos.to_i32_round();
                            state.execute_ui_action(UiAction::OpenContextMenu {
                                target: ContextTarget::Terminal,
                                pos: (p.x, p.y),
                            });
                            return;
                        }
                    } else {
                        state.focus_window(None);
                        if button == BTN_RIGHT {
                            let p = pos.to_i32_round();
                            state.execute_ui_action(UiAction::OpenContextMenu {
                                target: ContextTarget::Desktop,
                                pos: (p.x, p.y),
                            });
                            return;
                        }
                    }
                } else if !matches!(state.pointer_lock_mode(), PointerLockMode::Locked) {
                    if let Some((window, _)) = state.window_under_point(pos) {
                        if VeloxState::window_meta(&window).override_redirect {
                            if let Some(x11) = window.x11_surface() {
                                state.focus_override_redirect_x11(x11);
                            }
                        } else if state.focused_window().as_ref() != Some(&window) {
                            state.focus_window(Some(window));
                        }
                    }
                }
            }

            if button_state == ButtonState::Pressed {
                if !state.is_pointer_grabbed() && !state.ui.is_popup_open() {
                    let desired_under = resolve_pointer_target_for_motion(state, pos);
                    let needs_enter = state.pointer_mutex_depth == 0
                        && desired_under
                            .as_ref()
                            .is_some_and(|(t, _)| state.pointer.current_focus().as_ref() != Some(t));
                    if needs_enter {
                        state.pointer_motion(
                            desired_under,
                            &MotionEvent {
                                location: pos,
                                serial,
                                time,
                            },
                        );
                    }
                }
                if let Some(win) = state.focused_window() {
                    VeloxState::window_meta_mut(&win).last_input_at =
                        Some(std::time::Instant::now());
                }
            }
            state.pointer_button(&ButtonEvent {
                button,
                state: button_state,
                serial,
                time,
            });
        }
        InputEvent::PointerAxis { event } => {
            state.wake_from_user_input();
            state.needs_redraw = true;
            if state.screen_locked {
                return;
            }
            let vertical = event.amount(Axis::Vertical).unwrap_or(0.0);
            let total = state.ui.filtered_app_indices(&state.apps).len();
            if !state.is_focused_fullscreen_game_active() {
                if let Some(action) = state.ui.scroll_at(state.pointer_location, vertical, total) {
                    state.execute_ui_action(action);
                    return;
                }
            }

            let source = event.source();
            let horizontal = event.amount(Axis::Horizontal).unwrap_or(0.0);
            let horizontal_v120 = event.amount_v120(Axis::Horizontal);
            let vertical_v120 = event.amount_v120(Axis::Vertical);

            let mut frame =
                AxisFrame::new(EventTime::from_micros(event.time()).millis()).source(source);
            if horizontal != 0.0 {
                frame = frame.value(Axis::Horizontal, horizontal);
                if let Some(v) = horizontal_v120 {
                    frame = frame.v120(Axis::Horizontal, v as i32);
                }
            }
            if vertical != 0.0 {
                frame = frame.value(Axis::Vertical, vertical);
                if let Some(v) = vertical_v120 {
                    frame = frame.v120(Axis::Vertical, v as i32);
                }
            }
            if source == AxisSource::Finger {
                if event.amount(Axis::Horizontal) == Some(0.0) {
                    frame = frame.stop(Axis::Horizontal);
                }
                if event.amount(Axis::Vertical) == Some(0.0) {
                    frame = frame.stop(Axis::Vertical);
                }
            }

            state.pointer_axis(frame);
        }
        _ => {}
    }
}

fn select_mouse_motion_delta(
    raw_input: bool,
    sensitivity: f32,
    accel_delta: (f64, f64),
    unaccel_delta: (f64, f64),
) -> (f64, f64) {
    if raw_input {
        let scale = (1.0 + f64::from(sensitivity.clamp(-1.0, 1.0)) * 0.65).clamp(0.25, 2.0);
        (unaccel_delta.0 * scale, unaccel_delta.1 * scale)
    } else {
        accel_delta
    }
}

/// Filters relative mouse deltas for non-finite values, measures hardware polling rate (`Hz`),
/// and blocks isolated optical/RF sensor teleport spikes without holding back fast arm flicks.
pub fn filter_relative_mouse_delta(
    filter: &mut MouseMotionFilterState,
    dx: f64,
    dy: f64,
    utime_us: u64,
    anti_jump: bool,
    jump_threshold_px: u16,
) -> Option<(f64, f64)> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }

    let dt_us = filter
        .last_utime_us
        .and_then(|prev| utime_us.checked_sub(prev))
        .unwrap_or(0);
    filter.last_utime_us = Some(utime_us);
    if (100..=100_000).contains(&dt_us) {
        if filter.dt_ema_us <= 1.0 {
            filter.dt_ema_us = dt_us as f64;
        } else {
            filter.dt_ema_us = filter.dt_ema_us * 0.85 + (dt_us as f64) * 0.15;
        }
        if filter.dt_ema_us >= 100.0 {
            filter.polling_hz = (1_000_000.0 / filter.dt_ema_us)
                .round()
                .clamp(10.0, 8000.0) as u32;
        }
    } else if dt_us > 150_000 {
        filter.dt_ema_us = 0.0;
        filter.sustained_mag = 0.0;
        filter.last_vec = (0.0, 0.0);
    }

    let mag = dx.hypot(dy);
    if mag == 0.0 {
        return Some((0.0, 0.0));
    }

    if anti_jump {
        let thresh = f64::from(jump_threshold_px).clamp(60.0, 400.0);
        let rate_scale = if (6_000..=25_000).contains(&dt_us) {
            (dt_us as f64 / 4_000.0).clamp(1.0, 2.0)
        } else {
            1.0
        };
        let single_pkt_limit = thresh * rate_scale;
        let cold_spike = mag > single_pkt_limit && filter.sustained_mag < single_pkt_limit * 0.42;

        let (lx, ly) = filter.last_vec;
        let last_mag = lx.hypot(ly);
        let reverse_spinout = if last_mag > 4.0 && mag > thresh * 0.70 {
            let cos = (dx * lx + dy * ly) / (mag * last_mag);
            cos < -0.55
        } else {
            false
        };
        let impossible_warp = mag > thresh * 3.5;

        if cold_spike || reverse_spinout || impossible_warp {
            filter.jumps_blocked = filter.jumps_blocked.saturating_add(1);
            filter.sustained_mag *= 0.5;
            return None;
        }
    }

    filter.sustained_mag = if filter.sustained_mag == 0.0 {
        mag * 0.5
    } else {
        filter.sustained_mag * 0.65 + mag * 0.35
    };
    filter.last_vec = (dx, dy);
    Some((dx, dy))
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct MotionDisposition {
    wake: bool,
    allow_clients_and_ui: bool,
}

fn evaluate_pointer_motion(
    screen_locked: bool,
    prev: Point<f64, Logical>,
    next: Point<f64, Logical>,
) -> MotionDisposition {
    let dx = next.x - prev.x;
    let dy = next.y - prev.y;
    let moved_sq = dx * dx + dy * dy;
    let wake = if screen_locked {
        moved_sq >= 4.0
    } else {
        moved_sq > 0.0
    };
    MotionDisposition {
        wake,
        allow_clients_and_ui: !screen_locked,
    }
}

fn update_locked_cursor(state: &mut VeloxState, raw_pos: Point<f64, Logical>) {
    let pos = clamp_to_outputs(state, raw_pos);
    let disp = evaluate_pointer_motion(true, state.pointer_location, pos);
    state.pointer_location = pos;
    state.cursor_dirty = true;
    if disp.wake {
        state.wake_from_user_input();
    }
}

fn handle_pointer_motion(state: &mut VeloxState, pos: Point<f64, Logical>, time: u32) {
    let disp = evaluate_pointer_motion(state.screen_locked, state.pointer_location, pos);
    if !disp.allow_clients_and_ui {
        update_locked_cursor(state, pos);
        return;
    }
    state.pointer_location = pos;
    state.cursor_dirty = true;
    if disp.wake {
        state.wake_from_user_input();
    }

    if let Some((target, val)) = state.ui.update_slider_drag(pos) {
        state.needs_redraw = true;
        state.apply_slider_value(&target, val);
        return;
    }
    if state.ui.update_taskbar_tile_drag(pos) {
        state.needs_redraw = true;
        return;
    }
    if let Some((from_ws_idx, to_ws_idx)) = state.ui.update_app_tile_drag(pos) {
        if let Some(new_idx) = state.move_window_taskbar_slot(from_ws_idx, to_ws_idx) {
            state.ui.set_dragging_app_ws_idx(new_idx);
        }
        state.needs_redraw = true;
        return;
    }

    let fs_game_locked = state.is_focused_fullscreen_game_active();
    let pointer_confined =
        fs_game_locked || !matches!(state.pointer_lock_mode(), PointerLockMode::Free);

    if !fs_game_locked && state.ui.update_hover(pos) {
        state.needs_redraw = true;
    }
    if !pointer_confined && state.ui.captures_pointer(pos) && !state.is_pointer_grabbed() {
        if state.last_pointer_focus_wl.is_some()
            || (state.pointer_mutex_depth == 0 && state.pointer.current_focus().is_some())
        {
            let serial = SERIAL_COUNTER.next_serial();
            state.pointer_motion(
                None,
                &MotionEvent {
                    location: pos,
                    serial,
                    time,
                },
            );
        }
        state.cursor_status = CursorImageStatus::default_named();
        return;
    }

    if state.is_pointer_grabbed() {
        state.needs_redraw = true;
    }

    let serial = SERIAL_COUNTER.next_serial();
    let under = resolve_pointer_target_for_motion(state, pos);

    if !fs_game_locked
        && state.config.focus_follows_mouse
        && matches!(state.pointer_lock_mode(), PointerLockMode::Free)
        && !state.is_pointer_grabbed()
        && !state.ui.is_popup_open()
        && !state.ui.captures_pointer(pos)
        && !state.pointer_button_down
    {
        if let Some((window, _)) = state.window_under_point(pos) {
            let m = VeloxState::window_meta(&window);
            let is_fs = m.fullscreen;
            drop(m);
            if !is_fs
                && !state.is_game_window(&window)
                && state.focused_window().as_ref() != Some(&window)
            {
                // Hover focus must never auto-raise background windows on top of floating apps,
                // nor passively pull focus back into a background fullscreen/game window.
                state.focus_window_with_raise(Some(window), false);
                state.needs_redraw = true;
            }
        }
    }

    state.pointer_motion(
        under,
        &MotionEvent {
            location: pos,
            serial,
            time,
        },
    );
}

/// Chooses the reference output geometry for absolute pointer events (confined game output when active).
fn resolve_absolute_output_geo(
    state: &VeloxState,
    lock_mode: &PointerLockMode,
) -> Option<Rectangle<i32, Logical>> {
    match lock_mode {
        PointerLockMode::Confined(rect) => state
            .focused_window()
            .and_then(|w| state.output_for_window(&w))
            .and_then(|o| state.active_space().output_geometry(&o))
            .or(Some(*rect)),
        PointerLockMode::Locked => state
            .focused_window()
            .and_then(|w| state.output_for_window(&w))
            .and_then(|o| state.active_space().output_geometry(&o))
            .or_else(|| {
                state
                    .outputs
                    .first()
                    .and_then(|o| state.active_space().output_geometry(o))
            }),
        PointerLockMode::Free => state
            .outputs
            .first()
            .and_then(|o| state.active_space().output_geometry(o)),
    }
}

/// Ensures pointer motion never leaves the focused fullscreen game onto background layers or edges.
fn resolve_pointer_target_for_motion(
    state: &VeloxState,
    pos: Point<f64, Logical>,
) -> Option<(crate::state::FocusTarget, Point<f64, Logical>)> {
    let hit = state.surface_under(pos);
    let pointer_confined = state.is_focused_fullscreen_game_active()
        || !matches!(state.pointer_lock_mode(), PointerLockMode::Free);
    if !pointer_confined || state.is_pointer_grabbed() {
        return hit;
    }
    let Some(game_win) = state.focused_window() else {
        return hit;
    };
    let Some(game_target) = VeloxState::window_focus_target(&game_win) else {
        return hit;
    };
    if hit
        .as_ref()
        .is_some_and(|(target, _)| state.target_is_game_or_overlay(&game_win, target))
    {
        hit
    } else {
        let win_loc = state
            .active_space()
            .element_location(&game_win)
            .unwrap_or_default();
        let origin = (win_loc - game_win.geometry().loc).to_f64();
        Some((game_target, origin))
    }
}

fn clamp_to_rect(pos: Point<f64, Logical>, rect: Rectangle<i32, Logical>) -> Point<f64, Logical> {
    let min_x = rect.loc.x as f64;
    let min_y = rect.loc.y as f64;
    let max_x = (rect.loc.x + rect.size.w - 1).max(rect.loc.x) as f64;
    let max_y = (rect.loc.y + rect.size.h - 1).max(rect.loc.y) as f64;
    (pos.x.clamp(min_x, max_x), pos.y.clamp(min_y, max_y)).into()
}

fn clamp_to_outputs(state: &VeloxState, pos: Point<f64, Logical>) -> Point<f64, Logical> {
    let mut best_pt = pos;
    let mut best_dist2 = f64::MAX;
    for output in &state.outputs {
        if let Some(geo) = state.active_space().output_geometry(output) {
            let max_x = (geo.loc.x + geo.size.w - 1).max(geo.loc.x) as f64;
            let max_y = (geo.loc.y + geo.size.h - 1).max(geo.loc.y) as f64;
            let cx = pos.x.clamp(geo.loc.x as f64, max_x);
            let cy = pos.y.clamp(geo.loc.y as f64, max_y);
            let dx = pos.x - cx;
            let dy = pos.y - cy;
            let d2 = dx * dx + dy * dy;
            if d2 == 0.0 {
                return pos;
            }
            if d2 < best_dist2 {
                best_dist2 = d2;
                best_pt = (cx, cy).into();
            }
        }
    }
    best_pt
}

fn execute_action(state: &mut VeloxState, action: KeyAction) {
    match action {
        KeyAction::SpawnTerminal => {
            state.ui.close_popup();
            spawn_detached(&state.config.terminal_cmd);
        }
        KeyAction::LaunchFiles => {
            state.ui.close_popup();
            state.launch_default_files_app();
        }
        KeyAction::LaunchSettings => {
            if !state.is_taskbar_locked() && !state.is_focused_fullscreen_game_active() {
                state.launch_system_settings();
            }
        }
        KeyAction::ToggleStartMenu => {
            if !state.is_taskbar_locked() && !state.is_focused_fullscreen_game_active() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.ui.toggle_start_menu();
            }
        }
        KeyAction::ToggleAudioMixer => {
            if !state.is_taskbar_locked() && !state.is_focused_fullscreen_game_active() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.sys.send(SysCommand::RefreshNow);
                state.ui.toggle_audio_mixer();
            }
        }
        KeyAction::ToggleActiveApps => {
            if !state.is_taskbar_locked() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.sys.send(SysCommand::RefreshNow);
                state.ui.toggle_active_apps();
            }
        }
        KeyAction::ToggleCalendar => {
            if !state.is_taskbar_locked() && !state.is_focused_fullscreen_game_active() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.ui.toggle_calendar();
            }
        }
        KeyAction::ToggleQuickSettings => {
            if !state.is_taskbar_locked() && !state.is_focused_fullscreen_game_active() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.sys.send(SysCommand::RefreshNow);
                state.ui.toggle_quick_settings();
            }
        }
        KeyAction::ToggleTaskView => {
            if !state.is_taskbar_locked() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.ui.toggle_task_view();
            }
        }
        KeyAction::TogglePowerMenu => {
            if !state.is_taskbar_locked() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.ui.toggle_power_menu();
            }
        }
        KeyAction::LockScreen => {
            state.cursor_status = CursorImageStatus::default_named();
            state.lock_screen();
        }
        KeyAction::LockBackspace => {
            state.pop_lock_password_char();
            state.lock_error_msg.clear();
        }
        KeyAction::LockEscape => {
            state.clear_lock_password_input();
            state.lock_error_msg.clear();
        }
        KeyAction::LockEnter => {
            state.submit_lock_password();
        }
        KeyAction::LockChar(txt) => {
            if state.lock_password_input.len() < 128 {
                state.lock_password_input.push_str(&txt);
                state.lock_error_msg.clear();
            }
        }
        KeyAction::LockIgnore => {}
        KeyAction::ToggleNotifications => {
            if !state.is_taskbar_locked() && !state.is_focused_fullscreen_game_active() {
                state.deactivate_focused_pointer_constraint();
                state.cursor_status = CursorImageStatus::default_named();
                state.ui.toggle_notifications();
                if state.ui.active_popup == ActivePopup::Notifications {
                    state.notif_svc.mark_all_read();
                    state.refresh_notifications_and_ui_flags();
                }
            }
        }
        KeyAction::SeamlessReload => {
            state.prompt_reload_with_preflight("Manual compositor reload requested");
        }
        KeyAction::ShowDesktop => {
            state.deactivate_focused_pointer_constraint();
            state.cursor_status = CursorImageStatus::default_named();
            state.ui.close_popup();
            state.toggle_show_desktop();
        }
        KeyAction::CloseFocused => {
            if let Some(win) = state.focused_window() {
                state.close_window(&win);
            }
        }
        KeyAction::ToggleFloating => state.toggle_floating(),
        KeyAction::ToggleAlwaysOnTop => {
            if let Some(win) = state.focused_window() {
                state.toggle_always_on_top_for(&win);
            }
        }
        KeyAction::ToggleFullscreen => state.toggle_fullscreen(),
        KeyAction::ExpandMaximize => {
            if let Some(win) = state.focused_window() {
                state.expand_or_maximize_for(&win);
            }
        }
        KeyAction::ShrinkOrMinimize => {
            if let Some(win) = state.focused_window() {
                state.shrink_or_minimize_for(&win);
            }
        }
        KeyAction::SnapHalf(zone) => {
            if !state.is_focused_fullscreen_game_active() {
                if let Some(win) = state.focused_window() {
                    state.snap_direction_for(&win, zone);
                }
            }
        }
        KeyAction::StepAltTab { forward } => {
            state.deactivate_focused_pointer_constraint();
            state.cursor_status = CursorImageStatus::default_named();
            if state.ui.active_popup != crate::shell_ui::ActivePopup::AltTab {
                state.ui.active_alt_tab_output_name = state
                    .focused_output()
                    .map(|o| o.name())
                    .unwrap_or_default();
            }
            let total = state.alt_tab_windows_list().len();
            state.ui.step_alt_tab(total, forward);
        }
        KeyAction::CommitAltTab => state.commit_alt_tab(),
        KeyAction::FocusDir(dir) => {
            if !state.is_focused_fullscreen_game_active() {
                state.focus_direction(dir);
            }
        }
        KeyAction::SwapDir(dir) => {
            if !state.is_focused_fullscreen_game_active() {
                state.swap_window_direction(dir);
            }
        }
        KeyAction::SwitchWorkspace(idx) => {
            state.deactivate_focused_pointer_constraint();
            state.cursor_status = CursorImageStatus::default_named();
            state.ui.close_popup();
            self::switch_ws_and_redraw(state, idx);
        }
        KeyAction::StepWorkspace(delta) => {
            state.deactivate_focused_pointer_constraint();
            state.cursor_status = CursorImageStatus::default_named();
            state.ui.close_popup();
            let next = ((state.active_workspace as i32 + delta).rem_euclid(NUM_WORKSPACES as i32))
                as usize;
            self::switch_ws_and_redraw(state, next);
        }
        KeyAction::MoveToWorkspace(idx) => {
            if !state.is_focused_fullscreen_game_active() {
                state.move_focused_to_workspace(idx);
            }
        }
        KeyAction::MoveNextMonitor => {
            if !state.is_focused_fullscreen_game_active() {
                state.move_focused_to_next_monitor();
            }
        }
        KeyAction::CycleKeyboardLayout => {
            let next_layout = state.config.cycle_kb_layout();
            if state.config.save() {
                state.ignore_reload_mtime = crate::config::Config::config_modified_nanos();
            }
            state.apply_keyboard_config();
            tracing::info!(layout = %next_layout, "Cycled active XKB keyboard layout");
        }
        KeyAction::CancelActiveDrag => {
            state.cancel_active_move_grab();
        }
        KeyAction::Quit => {
            tracing::info!("Quit requested by user");
            state.should_quit = true;
        }
        KeyAction::VolumeUp => {
            let (cur, _) = state.sys_snap.default_output_vol();
            let max_vol = state.config.max_hardware_volume_pct() as i32;
            let next = (cur as i32 + 5).clamp(0, max_vol) as u8;
            state.config.saved_volume_pct = Some(next);
            state.hardware_dirty = true;
            state.sys.send(SysCommand::SetSinkVolume {
                name: "@DEFAULT_SINK@".to_string(),
                pct: next,
            });
            state.refresh_system_snapshot();
        }
        KeyAction::VolumeDown => {
            let (cur, _) = state.sys_snap.default_output_vol();
            let max_vol = state.config.max_hardware_volume_pct() as i32;
            let next = (cur as i32 - 5).clamp(0, max_vol) as u8;
            state.config.saved_volume_pct = Some(next);
            state.hardware_dirty = true;
            state.sys.send(SysCommand::SetSinkVolume {
                name: "@DEFAULT_SINK@".to_string(),
                pct: next,
            });
            state.refresh_system_snapshot();
        }
        KeyAction::VolumeMute => {
            state.sys.send(SysCommand::ToggleSinkMute {
                name: "@DEFAULT_SINK@".to_string(),
            });
            state.refresh_system_snapshot();
        }
        KeyAction::PopupEscape => {
            if state.ui.active_popup == ActivePopup::Notifications
                && state.ui.notif_reply_target.is_some()
            {
                state.ui.notif_reply_target = None;
                state.ui.notif_reply_draft.clear();
            } else if state.ui.active_popup == ActivePopup::NetworkBt
                && state.ui.wifi_password_target.is_some()
            {
                state.ui.wifi_password_target = None;
                crate::updates::zeroize_string(&mut state.ui.wifi_password_draft);
            } else if state.ui.active_popup == ActivePopup::Bluetooth
                && state.sys_snap.bt_pairing_prompt.is_some()
            {
                if let Some(prompt) = state.sys_snap.bt_pairing_prompt.clone() {
                    crate::updates::zeroize_string(&mut state.ui.bt_pin_draft);
                    state.execute_ui_action(UiAction::RespondBluetoothPairing {
                        prompt_id: prompt.id,
                        accepted: false,
                        input: None,
                    });
                }
            } else if state.ui.active_popup == ActivePopup::UnresponsiveApp {
                state.wait_unresponsive_app();
            } else {
                state.ui.close_popup();
                state.sync_focused_pointer_constraint();
            }
        }
        KeyAction::PopupBackspace => {
            if state.ui.active_popup == ActivePopup::Notifications
                && state.ui.notif_reply_target.is_some()
            {
                state.ui.notif_reply_draft.pop();
            } else if state.ui.active_popup == ActivePopup::NetworkBt
                && state.ui.wifi_password_target.is_some()
            {
                crate::updates::pop_secret_char(&mut state.ui.wifi_password_draft);
            } else if state.ui.active_popup == ActivePopup::Bluetooth
                && state.sys_snap.bt_pairing_prompt.is_some()
            {
                crate::updates::pop_secret_char(&mut state.ui.bt_pin_draft);
            } else {
                state.ui.search_query.pop();
                state.ui.app_scroll = 0;
                state.ui.selected_app_row = 0;
                state.ui.apply_search_smart_switch(&state.apps);
            }
        }
        KeyAction::PopupUp => {
            state.ui.selected_app_row = state.ui.selected_app_row.saturating_sub(1);
            if state.ui.selected_app_row < state.ui.app_scroll {
                state.ui.app_scroll = state.ui.selected_app_row;
            }
        }
        KeyAction::PopupDown => {
            let total = state.ui.filtered_app_indices(&state.apps).len();
            if total > 0 {
                state.ui.selected_app_row = (state.ui.selected_app_row + 1).min(total - 1);
                if state.ui.selected_app_row >= state.ui.app_scroll + 8 {
                    state.ui.app_scroll = state.ui.selected_app_row - 7;
                }
            }
        }
        KeyAction::PopupEnter => {
            if matches!(state.ui.active_popup, ActivePopup::ReloadConfirm { .. }) {
                if state
                    .ui
                    .reload_report
                    .as_ref()
                    .is_none_or(|r| r.all_checks_ok)
                {
                    state.trigger_seamless_reload();
                }
            } else if matches!(
                state.ui.active_popup,
                ActivePopup::UpdateAvailable | ActivePopup::UnresponsiveApp
            ) {
                // Require explicit action button click for downloads/installs/kills.
            } else if state.ui.active_popup == ActivePopup::Notifications {
                if let Some(id) = state.ui.notif_reply_target.take() {
                    let reply = std::mem::take(&mut state.ui.notif_reply_draft);
                    state.notif_svc.send_reply(id, &reply);
                    state.refresh_notifications_and_ui_flags();
                }
            } else if state.ui.active_popup == ActivePopup::NetworkBt
                && state.ui.wifi_password_target.is_some()
            {
                state.execute_ui_action(UiAction::SubmitWifiPassword);
            } else if state.ui.active_popup == ActivePopup::Bluetooth {
                if let Some(prompt) = state.sys_snap.bt_pairing_prompt.clone() {
                    let typed = (!state.ui.bt_pin_draft.trim().is_empty())
                        .then(|| state.ui.bt_pin_draft.trim().to_string());
                    state.execute_ui_action(UiAction::RespondBluetoothPairing {
                        prompt_id: prompt.id,
                        accepted: true,
                        input: typed,
                    });
                }
            } else {
                let filtered = state.ui.filtered_app_indices(&state.apps);
                if let Some(&app_idx) = filtered.get(state.ui.selected_app_row) {
                    state.launch_app_by_index(app_idx);
                }
            }
        }
        KeyAction::PopupChar(txt) => {
            if !txt.is_empty() {
                if state.ui.active_popup == ActivePopup::Notifications
                    && state.ui.notif_reply_target.is_some()
                {
                    state.ui.notif_reply_draft.push_str(&txt);
                } else if state.ui.active_popup == ActivePopup::NetworkBt
                    && state.ui.wifi_password_target.is_some()
                {
                    state.ui.wifi_password_draft.push_str(&txt);
                } else if state.ui.active_popup == ActivePopup::Bluetooth
                    && state.sys_snap.bt_pairing_prompt.is_some()
                {
                    if state.ui.bt_pin_draft.len() < 32 {
                        state.ui.bt_pin_draft.push_str(&txt);
                    }
                } else {
                    state.ui.search_query.push_str(&txt);
                    state.ui.app_scroll = 0;
                    state.ui.selected_app_row = 0;
                    state.ui.apply_search_smart_switch(&state.apps);
                }
            }
        }
    }
    state.needs_redraw = true;
}

fn shortcut_id_to_action(id: &str) -> Option<KeyAction> {
    Some(match id {
        "start_menu" => KeyAction::ToggleStartMenu,
        "lock_screen" => KeyAction::LockScreen,
        "power_menu" => KeyAction::TogglePowerMenu,
        "launch_terminal" => KeyAction::SpawnTerminal,
        "launch_files" => KeyAction::LaunchFiles,
        "launch_settings" => KeyAction::LaunchSettings,
        "audio_mixer" => KeyAction::ToggleAudioMixer,
        "quick_settings" => KeyAction::ToggleQuickSettings,
        "notifications" => KeyAction::ToggleNotifications,
        "calendar" => KeyAction::ToggleCalendar,
        "active_apps" => KeyAction::ToggleActiveApps,
        "task_view" => KeyAction::ToggleTaskView,
        "alt_tab_next" => KeyAction::StepAltTab { forward: true },
        "close_window" => KeyAction::CloseFocused,
        "show_desktop" => KeyAction::ShowDesktop,
        "snap_left" => KeyAction::SnapHalf(SnapZone::LeftHalf),
        "snap_right" => KeyAction::SnapHalf(SnapZone::RightHalf),
        "expand_maximize" => KeyAction::ExpandMaximize,
        "shrink_minimize" => KeyAction::ShrinkOrMinimize,
        "toggle_floating" => KeyAction::ToggleFloating,
        "toggle_fullscreen" => KeyAction::ToggleFullscreen,
        "toggle_always_on_top" => KeyAction::ToggleAlwaysOnTop,
        "move_next_monitor" => KeyAction::MoveNextMonitor,
        "workspace_prev" => KeyAction::StepWorkspace(-1),
        "workspace_next" => KeyAction::StepWorkspace(1),
        "cycle_kb_layout" => KeyAction::CycleKeyboardLayout,
        "seamless_reload" => KeyAction::SeamlessReload,
        "quit_session" => KeyAction::Quit,
        other => {
            if let Some(n) = other.strip_prefix("move_ws_").and_then(|s| s.parse::<usize>().ok()) {
                if (1..=9).contains(&n) {
                    return Some(KeyAction::MoveToWorkspace(n - 1));
                }
            }
            if let Some(n) = other.strip_prefix("ws_").and_then(|s| s.parse::<usize>().ok()) {
                if (1..=9).contains(&n) {
                    return Some(KeyAction::SwitchWorkspace(n - 1));
                }
            }
            return None;
        }
    })
}

fn switch_ws_and_redraw(state: &mut VeloxState, idx: usize) {
    state.switch_workspace(idx);
}

fn extract_typed_text_from_key(
    kb_layout: &str,
    modifiers: &smithay::input::keyboard::ModifiersState,
    sym_char: Option<char>,
    utf8: Option<&str>,
) -> Option<String> {
    if modifiers.logo {
        return None;
    }
    let has_non_ascii_utf8 = utf8
        .is_some_and(|s| s.chars().any(|c| !c.is_ascii() && !c.is_control()));
    let has_non_ascii_sym = sym_char.is_some_and(|c| !c.is_ascii() && !c.is_control());

    // 1. Direct XKB UTF-8 output (handles Level3 AltGr diacritics & dead-key composition)
    if (!modifiers.ctrl && !modifiers.alt) || modifiers.iso_level3_shift || has_non_ascii_utf8 {
        if let Some(s) = utf8 {
            let clean: String = s.chars().filter(|c| !c.is_control()).collect();
            if !clean.is_empty() {
                return Some(clean);
            }
        }
    }
    // 2. Direct keysym char
    if (!modifiers.ctrl && !modifiers.alt) || modifiers.iso_level3_shift || has_non_ascii_sym {
        if let Some(ch) = sym_char {
            if !ch.is_control() {
                return Some(ch.to_string());
            }
        }
    }
    // 3. Fallback for Polish programmer layout when physical keyboard maps Right Alt to Alt_R or Ctrl+Alt
    if kb_layout.trim().eq_ignore_ascii_case("pl")
        && (modifiers.iso_level3_shift || modifiers.alt)
    {
        if let Some(ch) = sym_char {
            if let Some(mapped) = crate::keyboard::polish_programmer_altgr_char(ch, modifiers.shift)
            {
                return Some(mapped.to_string());
            }
        }
    }
    None
}

pub fn spawn_detached(cmd: &str) {
    use std::os::unix::process::CommandExt;
    let mut command = std::process::Command::new("sh");
    command
        .arg("-c")
        .arg(cmd)
        .stdin(std::process::Stdio::null())
        .stdout(std::process::Stdio::null())
        .stderr(std::process::Stdio::null());
    unsafe {
        command.pre_exec(|| {
            libc::setsid();
            Ok(())
        });
    }
    if let Err(err) = command.spawn() {
        tracing::warn!(?err, cmd, "Failed to spawn command");
    }
}

struct EventTime(u64);

impl EventTime {
    fn from_micros(usec: u64) -> Self {
        Self(usec)
    }

    fn millis(&self) -> u32 {
        (self.0 / 1000) as u32
    }
}

fn update_forwarded_down_key(
    down: &mut std::collections::HashSet<u32>,
    keycode: u32,
    state: KeyState,
) {
    match state {
        KeyState::Pressed => {
            down.insert(keycode);
        }
        KeyState::Released => {
            down.remove(&keycode);
        }
    }
}

fn take_forwarded_release(
    down: &mut std::collections::HashSet<u32>,
    keycode: u32,
    state: KeyState,
) -> bool {
    state == KeyState::Released && down.remove(&keycode)
}

#[cfg(test)]
mod tests {
    use smithay::backend::input::KeyState;
    use smithay::utils::{Logical, Point, Rectangle};
    use std::collections::HashSet;

    use super::{
        MotionDisposition, MouseMotionFilterState, clamp_to_rect, evaluate_pointer_motion,
        filter_relative_mouse_delta, select_mouse_motion_delta, take_forwarded_release,
        update_forwarded_down_key,
    };

    #[test]
    fn clamp_to_rect_prevents_game_pointer_escape_on_primary_and_secondary_monitors() {
        let primary = Rectangle::<i32, Logical>::new((0, 0).into(), (1920, 1080).into());
        let escaped_right = clamp_to_rect(Point::from((2450.0, 500.0)), primary);
        assert_eq!(escaped_right, Point::from((1919.0, 500.0)));
        let escaped_neg = clamp_to_rect(Point::from((-40.0, -12.0)), primary);
        assert_eq!(escaped_neg, Point::from((0.0, 0.0)));

        let secondary = Rectangle::<i32, Logical>::new((1920, 0).into(), (2560, 1440).into());
        let left_leak = clamp_to_rect(Point::from((1200.0, 720.0)), secondary);
        assert_eq!(left_leak, Point::from((1920.0, 720.0)));
        let bottom_leak = clamp_to_rect(Point::from((3100.0, 1600.0)), secondary);
        assert_eq!(bottom_leak, Point::from((3100.0, 1439.0)));
    }

    #[test]
    fn intercepted_alt_tab_release_flushes_forwarded_modifier_key() {
        let mut down = HashSet::new();
        let alt_l = 64u32;
        let tab = 23u32;

        // Alt_L press forwarded, Tab press intercepted, Alt_L release intercepted on CommitAltTab.
        update_forwarded_down_key(&mut down, alt_l, KeyState::Pressed);
        assert!(down.contains(&alt_l));
        assert!(!take_forwarded_release(&mut down, tab, KeyState::Pressed));
        assert!(!take_forwarded_release(&mut down, tab, KeyState::Released));
        assert!(take_forwarded_release(&mut down, alt_l, KeyState::Released));
        assert!(!down.contains(&alt_l));
        assert!(!take_forwarded_release(&mut down, alt_l, KeyState::Released));
    }

    #[test]
    fn locked_pointer_motion_never_forwards_to_clients_or_ui() {
        let locked_big = evaluate_pointer_motion(
            true,
            Point::from((100.0, 100.0)),
            Point::from((110.0, 100.0)),
        );
        assert_eq!(
            locked_big,
            MotionDisposition {
                wake: true,
                allow_clients_and_ui: false,
            }
        );

        let locked_jitter = evaluate_pointer_motion(
            true,
            Point::from((100.0, 100.0)),
            Point::from((101.0, 100.5)),
        );
        assert_eq!(
            locked_jitter,
            MotionDisposition {
                wake: false,
                allow_clients_and_ui: false,
            }
        );

        let unlocked = evaluate_pointer_motion(
            false,
            Point::from((100.0, 100.0)),
            Point::from((120.0, 120.0)),
        );
        assert_eq!(
            unlocked,
            MotionDisposition {
                wake: true,
                allow_clients_and_ui: true,
            }
        );

        // Micro-precision unlocked mouse motion must also wake idle battery-saver immediately.
        let unlocked_micro = evaluate_pointer_motion(
            false,
            Point::from((100.0, 100.0)),
            Point::from((100.4, 100.0)),
        );
        assert_eq!(
            unlocked_micro,
            MotionDisposition {
                wake: true,
                allow_clients_and_ui: true,
            }
        );
    }

    #[test]
    fn mouse_anti_jump_blocks_sensor_spikes_preserves_fast_flicks_and_measures_hz() {
        let mut f = MouseMotionFilterState::default();
        // Genuine 1000Hz ramp-up flick passes untouched and measures ~1000Hz.
        let mut t = 1_000_000u64;
        for step in [8.0, 22.0, 48.0, 75.0, 95.0, 115.0] {
            t += 1000;
            let got = filter_relative_mouse_delta(&mut f, step, 4.0, t, true, 140);
            assert_eq!(got, Some((step, 4.0)));
        }
        assert!((900..=1100).contains(&f.polling_hz));
        assert_eq!(f.jumps_blocked, 0);

        // Sudden 180-deg reverse sensor spinout spike during motion gets suppressed cleanly.
        t += 1000;
        let spinout = filter_relative_mouse_delta(&mut f, -130.0, -5.0, t, true, 140);
        assert_eq!(spinout, None);
        assert_eq!(f.jumps_blocked, 1);

        // After idle gap, a cold teleport spike from rest gets suppressed cleanly.
        t += 300_000;
        let teleport = filter_relative_mouse_delta(&mut f, 260.0, -40.0, t, true, 140);
        assert_eq!(teleport, None);
        assert_eq!(f.jumps_blocked, 2);

        // Direct raw input helper keeps 1:1 unaccel counts when sensitivity == 0.0.
        assert_eq!(
            select_mouse_motion_delta(true, 0.0, (12.4, -3.2), (8.0, -2.0)),
            (8.0, -2.0)
        );
    }
}
