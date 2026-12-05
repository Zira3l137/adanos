//! Every command with a keyboard shortcut. The same actions back the buttons, so each command
//! behaves the same however it is given.

use std::rc::Rc;

use gpui_kit::Action;
use gpui_kit::App;
use gpui_kit::KeyBinding;
use gpui_kit::KeyBindingContextPredicate;
use gpui_kit::actions;

actions!(
    adanos,
    [
        OpenGame,
        ReloadGame,
        GameSettings,
        ToggleTheme,
        Quit,
        FocusSearch,
        GoBack,
        GoForward,
        SelectNext,
        SelectPrevious,
        SelectFirst,
        SelectLast,
        PageDown,
        PageUp,
        PreviousClass,
        NextClass,
        ShowContent,
        ShowSaves,
        ShowTranslation,
        ShowConflicts,
        WriteSave,
    ]
);

pub const WORKSPACE: &str = "Workspace";
pub const BROWSER: &str = "Browser";
pub const SAVES: &str = "Saves";

/// `secondary-` stands for the platform's usual modifier, Cmd on macOS and Ctrl elsewhere, which
/// only a binding loaded against the running platform can resolve.
fn binding(keys: &str, action: impl Action, context: &str, cx: &App) -> KeyBinding {
    let context = KeyBindingContextPredicate::parse(context).ok().map(Rc::new);
    KeyBinding::load(keys, Box::new(action), context, false, None, cx).expect("a valid key binding")
}

pub fn bind(cx: &mut App) {
    let bindings = [
        binding("secondary-o", OpenGame, WORKSPACE, cx),
        binding("f5", ReloadGame, WORKSPACE, cx),
        binding("secondary-q", Quit, WORKSPACE, cx),
        binding("secondary-1", ShowContent, WORKSPACE, cx),
        binding("secondary-2", ShowSaves, WORKSPACE, cx),
        binding("secondary-3", ShowTranslation, WORKSPACE, cx),
        binding("secondary-4", ShowConflicts, WORKSPACE, cx),
        binding("secondary-s", WriteSave, SAVES, cx),
        binding("secondary-f", FocusSearch, BROWSER, cx),
        binding("alt-left", GoBack, BROWSER, cx),
        binding("alt-right", GoForward, BROWSER, cx),
        binding("down", SelectNext, BROWSER, cx),
        binding("up", SelectPrevious, BROWSER, cx),
        binding("home", SelectFirst, BROWSER, cx),
        binding("end", SelectLast, BROWSER, cx),
        binding("pagedown", PageDown, BROWSER, cx),
        binding("pageup", PageUp, BROWSER, cx),
        binding("ctrl-pageup", PreviousClass, BROWSER, cx),
        binding("ctrl-pagedown", NextClass, BROWSER, cx),
    ];
    cx.bind_keys(bindings);
}
