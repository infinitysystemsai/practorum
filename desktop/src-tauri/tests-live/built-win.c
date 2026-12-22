// A Windows program for the live tests of desk/win/built.rs, built inside WSL by built-win.sh. Alone it opens a window and starts
// copies of itself in four ways, each with a window named by its argument; "built.exe.log" beside it says what Windows answered,
// and with what rights and which of the app's variables it runs.
#include <windows.h>
#include <stdio.h>

static char self[MAX_PATH], log_[MAX_PATH + 8];

static void say(const char *what, BOOL ok) {
    FILE *f = fopen(log_, "a");
    if (f) { fprintf(f, "%s %s %lu\n", what, ok ? "yes" : "no", ok ? 0 : GetLastError()); fclose(f); }
}

static void tell(const char *what, const char *value) {
    FILE *f = fopen(log_, "a");
    if (f) { fprintf(f, "%s %s\n", what, value); fclose(f); }
}

static void rights(void) {
    SID_IDENTIFIER_AUTHORITY nt = SECURITY_NT_AUTHORITY;
    PSID admins = NULL;
    BOOL is = FALSE;
    if (AllocateAndInitializeSid(&nt, 2, SECURITY_BUILTIN_DOMAIN_RID, DOMAIN_ALIAS_RID_ADMINS, 0, 0, 0, 0, 0, 0, &admins)) {
        if (!CheckTokenMembership(NULL, admins, &is)) is = TRUE;   /* not known counts as yes */
        FreeSid(admins);
    }
    tell("admin", is ? "yes" : "no");
    HANDLE t;
    DWORD level = 0, n = 0;
    union { TOKEN_MANDATORY_LABEL l; char b[64]; } label;
    if (OpenProcessToken(GetCurrentProcess(), TOKEN_QUERY, &t)) {
        if (GetTokenInformation(t, TokenIntegrityLevel, &label, sizeof label, &n))
            level = *GetSidSubAuthority(label.l.Label.Sid, *GetSidSubAuthorityCount(label.l.Label.Sid) - 1);
        CloseHandle(t);
    }
    char v[16];
    snprintf(v, sizeof v, "%lu", level);
    tell("integrity", v);
    const char *names[] = { "PRACTORUM_LIVE_DESK", "PRACTORUM_BUILT", "PATH" };
    for (int i = 0; i < 3; i++) {
        char what[40];
        snprintf(what, sizeof what, "env %s", names[i]);
        tell(what, getenv(names[i]) ? "yes" : "no");
    }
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
        rights();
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
