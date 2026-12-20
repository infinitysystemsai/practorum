// A Windows program for the live tests of desk/win/built.rs, built inside WSL by built-win.sh. Alone it opens a window and starts
// copies of itself in four ways, each with a window named by its argument; "built.exe.log" beside it says what Windows answered.
#include <windows.h>
#include <stdio.h>

static char self[MAX_PATH], log_[MAX_PATH + 8];

static void say(const char *what, BOOL ok) {
    FILE *f = fopen(log_, "a");
    if (f) { fprintf(f, "%s %s %lu\n", what, ok ? "yes" : "no", ok ? 0 : GetLastError()); fclose(f); }
}

static BOOL start(char *line, DWORD flags) {
    STARTUPINFOA s = { sizeof s };
    PROCESS_INFORMATION p;
    s.dwFlags = STARTF_USESHOWWINDOW; s.wShowWindow = SW_SHOWNOACTIVATE;
    return CreateProcessA(NULL, line, NULL, NULL, FALSE, flags, NULL, NULL, &s, &p);
}

static LRESULT CALLBACK on(HWND h, UINT m, WPARAM w, LPARAM l) {
    if (m == WM_DESTROY) PostQuitMessage(0);
    return DefWindowProcA(h, m, w, l);
}

int WINAPI WinMain(HINSTANCE me, HINSTANCE none, LPSTR arg, int show) {
    char title[80], line[2 * MAX_PATH + 300];
    GetModuleFileNameA(NULL, self, MAX_PATH);
    snprintf(log_, sizeof log_, "%s.log", self);
    snprintf(title, sizeof title, "Built %s", *arg ? arg : "main");
    WNDCLASSA c = { 0 };
    c.lpfnWndProc = on; c.hInstance = me; c.lpszClassName = "built"; c.hbrBackground = (HBRUSH)(COLOR_WINDOW + 1);
    RegisterClassA(&c);
    CreateWindowA("built", title, WS_OVERLAPPEDWINDOW | WS_VISIBLE, 60, 60, 420, 300, NULL, NULL, me, NULL);
    if (!*arg) {
        snprintf(line, sizeof line, "\"%s\" child", self);
        say("child", start(line, 0));
        snprintf(line, sizeof line, "\"%s\" away", self);
        say("away", start(line, CREATE_BREAKAWAY_FROM_JOB));
        say("shell", (INT_PTR)ShellExecuteA(NULL, "open", self, "shell", NULL, SW_SHOWNOACTIVATE) > 32);
        snprintf(line, sizeof line, "powershell -NoProfile -WindowStyle Hidden -Command \"Invoke-CimMethod Win32_Process Create -Arguments "
                                    "@{CommandLine='%s service'}\"", self);
        say("service", start(line, CREATE_NO_WINDOW));
    }
    MSG m;
    while (GetMessageA(&m, NULL, 0, 0) > 0) { TranslateMessage(&m); DispatchMessageA(&m); }
    return 0;
}
