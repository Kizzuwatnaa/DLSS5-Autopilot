// dlss5-mirror.exe - DLSS 5 on any window (EXPERIMENTAL), the helper of
// core/mirror.py. Part of DLSS5-Autopilot, MIT licence (LICENSE).
//
// A borderless window laid exactly over a chosen window (or a whole
// monitor) that shows what is under it, one frame behind, through its own
// D3D11 swap chain. ReShade and the DLSS 5 feeder, installed beside this exe
// by the tool's feeder route, hook that swap chain, so the neural pass runs
// over whatever the chosen window shows - a video, an emulator, a program
// that takes no proxy DLL.
//
//   capture : DXGI Desktop Duplication of the monitor the target is on,
//             cropped to the target's client area
//   present : a flip-model D3D11 swap chain the size of that area
//   window  : topmost, never takes focus (WS_EX_NOACTIVATE), the mouse
//             passes through to the window beneath (WS_EX_TRANSPARENT), and
//             excluded from capture (WDA_EXCLUDEFROMCAPTURE) so the
//             duplication never sees the mirror itself
//
//   dlss5-mirror.exe --window <hwnd> [--log <file>] [--seconds N]
//   dlss5-mirror.exe --rect <left,top,right,bottom> [--log <file>] [--seconds N]
//
// Ctrl+Alt+Shift+M (a global hotkey: the mirror never has focus) closes it, and it
// closes itself when the target window goes away. Exit codes: 0 closed, 2
// bad arguments, 3 the target is gone or off every monitor, 4 the desktop
// could not be captured or shown.
//
// Measured on the research build (_research/mirror, 2026-09-07, RTX 4060
// Ti): 100 frames/s alone at 1080p, NR on it at 51 fps; behind a 90-fps game
// both the mirror and the game fell to single digits. core/mirror.py refuses
// to start while a game runs for that reason.
//
// Build: build.bat (MSVC, /O2, static CRT) -> out\dlss5-mirror.exe
#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <windows.h>
#include <d3d11.h>
#include <dxgi1_2.h>
#include <dxgi1_5.h>
#include <cstdio>
#include <cstdlib>
#include <cstring>
#include <cwchar>
#include <cstdarg>
#include <algorithm>

#ifndef WDA_EXCLUDEFROMCAPTURE
#define WDA_EXCLUDEFROMCAPTURE 0x00000011
#endif

template <class T> struct Com {
    T* p = nullptr;
    ~Com() { reset(); }
    void reset() { if (p) { p->Release(); p = nullptr; } }
    T** operator&() { reset(); return &p; }
    T* operator->() { return p; }
    operator T*() { return p; }
};

static FILE* g_log = nullptr;
static bool g_quit = false;
static const int HOTKEY_ID = 0x4d31;

static void say(const char* fmt, ...) {
    char buf[512];
    va_list a;
    va_start(a, fmt);
    vsnprintf(buf, sizeof(buf), fmt, a);
    va_end(a);
    SYSTEMTIME t;
    GetLocalTime(&t);
    printf("%s\n", buf);
    fflush(stdout);
    if (g_log) {
        fprintf(g_log, "%02d:%02d:%02d [mirror] %s\n", t.wHour, t.wMinute, t.wSecond, buf);
        fflush(g_log);
    }
}

static LRESULT CALLBACK WndProc(HWND h, UINT m, WPARAM w, LPARAM l) {
    switch (m) {
    case WM_DESTROY: g_quit = true; PostQuitMessage(0); return 0;
    case WM_ERASEBKGND: return 1;
    case WM_MOUSEACTIVATE: return MA_NOACTIVATE;
    case WM_NCHITTEST: return HTTRANSPARENT;
    }
    return DefWindowProcW(h, m, w, l);
}

static BOOL WINAPI CtrlHandler(DWORD) { g_quit = true; return TRUE; }

// The target's client area in screen coordinates; false when it is gone.
static bool target_rect(HWND target, const RECT& fixed, RECT* out) {
    if (!target) { *out = fixed; return true; }
    if (!IsWindow(target)) return false;
    RECT c{};
    if (!GetClientRect(target, &c)) return false;
    POINT tl{c.left, c.top}, br{c.right, c.bottom};
    ClientToScreen(target, &tl);
    ClientToScreen(target, &br);
    *out = RECT{tl.x, tl.y, br.x, br.y};
    return true;
}

struct Dup {
    Com<IDXGIAdapter1> adapter;
    Com<IDXGIOutput1> output;
    Com<IDXGIOutputDuplication> dup;
    RECT desk{};
};

// The DXGI output that holds the centre of `r`.
static bool find_output(IDXGIFactory1* f, const RECT& r, Dup* d) {
    LONG cx = (r.left + r.right) / 2, cy = (r.top + r.bottom) / 2;
    Com<IDXGIAdapter1> a;
    for (UINT ai = 0; f->EnumAdapters1(ai, &a) != DXGI_ERROR_NOT_FOUND; ++ai) {
        Com<IDXGIOutput> o;
        for (UINT oi = 0; a->EnumOutputs(oi, &o) != DXGI_ERROR_NOT_FOUND; ++oi) {
            DXGI_OUTPUT_DESC od{};
            o->GetDesc(&od);
            const RECT& dr = od.DesktopCoordinates;
            if (cx >= dr.left && cx < dr.right && cy >= dr.top && cy < dr.bottom) {
                d->adapter.p = a.p; a.p = nullptr;
                o->QueryInterface(__uuidof(IDXGIOutput1), (void**)&d->output);
                d->desk = dr;
                return d->output.p != nullptr;
            }
        }
    }
    return false;
}

int main(int argc, char** argv) {
    HWND target = nullptr;
    RECT fixed{};
    bool have_rect = false;
    const char* logpath = nullptr;
    double seconds = 0.0;
    for (int i = 1; i < argc; ++i) {
        if (!strcmp(argv[i], "--window") && i + 1 < argc) {
            target = (HWND)(INT_PTR)_strtoi64(argv[++i], nullptr, 0);
        } else if (!strcmp(argv[i], "--rect") && i + 1 < argc) {
            long l, t, r, b;
            if (sscanf(argv[++i], "%ld,%ld,%ld,%ld", &l, &t, &r, &b) == 4 && r > l && b > t) {
                fixed = RECT{l, t, r, b};
                have_rect = true;
            }
        } else if (!strcmp(argv[i], "--log") && i + 1 < argc) {
            logpath = argv[++i];
        } else if (!strcmp(argv[i], "--seconds") && i + 1 < argc) {
            seconds = atof(argv[++i]);
        } else {
            fprintf(stderr, "unknown argument %s\n", argv[i]);
            return 2;
        }
    }
    if (!target == !have_rect) {
        fprintf(stderr, "usage: dlss5-mirror.exe --window <hwnd> | --rect <l,t,r,b> [--log <file>] [--seconds N]\n");
        return 2;
    }
    if (logpath) g_log = fopen(logpath, "a");
    SetConsoleCtrlHandler(CtrlHandler, TRUE);
    SetProcessDpiAwarenessContext(DPI_AWARENESS_CONTEXT_PER_MONITOR_AWARE_V2);
    // Above-normal CPU priority only: the GPU scheduling class (D3DKMT) is
    // refused for a normal user and did not help on the research build.
    SetPriorityClass(GetCurrentProcess(), ABOVE_NORMAL_PRIORITY_CLASS);

    RECT tr{};
    if (!target_rect(target, fixed, &tr) || tr.right - tr.left < 16 || tr.bottom - tr.top < 16) {
        say("the target window is gone or too small");
        return 3;
    }
    Com<IDXGIFactory1> factory;
    if (FAILED(CreateDXGIFactory1(__uuidof(IDXGIFactory1), (void**)&factory))) { say("no DXGI factory"); return 4; }
    Dup d;
    if (!find_output(factory, tr, &d)) { say("the target is on no monitor DXGI knows"); return 3; }

    Com<ID3D11Device> dev;
    Com<ID3D11DeviceContext> ctx;
    D3D_FEATURE_LEVEL fl;
    if (FAILED(D3D11CreateDevice(d.adapter, D3D_DRIVER_TYPE_UNKNOWN, nullptr, D3D11_CREATE_DEVICE_BGRA_SUPPORT,
                                 nullptr, 0, D3D11_SDK_VERSION, &dev, &fl, &ctx))) {
        say("D3D11CreateDevice failed");
        return 4;
    }
    HRESULT hr = d.output->DuplicateOutput(dev, &d.dup);
    if (FAILED(hr)) { say("DuplicateOutput failed 0x%08lx", hr); return 4; }

    WNDCLASSW wc{};
    wc.lpfnWndProc = WndProc;
    wc.hInstance = GetModuleHandleW(nullptr);
    wc.lpszClassName = L"dlss5-mirror";
    RegisterClassW(&wc);
    DWORD ex = WS_EX_TOPMOST | WS_EX_NOACTIVATE | WS_EX_TRANSPARENT | WS_EX_LAYERED | WS_EX_TOOLWINDOW;
    int w = tr.right - tr.left, h = tr.bottom - tr.top;
    HWND hwnd = CreateWindowExW(ex, wc.lpszClassName, L"DLSS 5 mirror", WS_POPUP, tr.left, tr.top, w, h,
                                nullptr, nullptr, wc.hInstance, nullptr);
    if (!hwnd) { say("no window"); return 4; }
    SetLayeredWindowAttributes(hwnd, 0, 255, LWA_ALPHA);
    if (!SetWindowDisplayAffinity(hwnd, WDA_EXCLUDEFROMCAPTURE))
        say("warning: WDA_EXCLUDEFROMCAPTURE refused (%lu) - the mirror will see itself", GetLastError());
    ShowWindow(hwnd, SW_SHOWNOACTIVATE);
    if (!RegisterHotKey(nullptr, HOTKEY_ID, MOD_CONTROL | MOD_ALT | MOD_SHIFT | MOD_NOREPEAT, 'M'))
        say("warning: Ctrl+Alt+Shift+M is taken by another program - close the mirror from the tool");

    Com<IDXGIFactory2> factory2;
    factory->QueryInterface(__uuidof(IDXGIFactory2), (void**)&factory2);
    DXGI_SWAP_CHAIN_DESC1 sd{};
    sd.Width = w;
    sd.Height = h;
    sd.Format = DXGI_FORMAT_B8G8R8A8_UNORM;
    sd.SampleDesc.Count = 1;
    sd.BufferUsage = DXGI_USAGE_RENDER_TARGET_OUTPUT;
    sd.BufferCount = 2;
    sd.SwapEffect = DXGI_SWAP_EFFECT_FLIP_DISCARD;
    sd.Scaling = DXGI_SCALING_STRETCH;
    BOOL tearing = FALSE;
    {
        Com<IDXGIFactory5> f5;
        if (SUCCEEDED(factory->QueryInterface(__uuidof(IDXGIFactory5), (void**)&f5)))
            f5->CheckFeatureSupport(DXGI_FEATURE_PRESENT_ALLOW_TEARING, &tearing, sizeof(tearing));
    }
    if (tearing) sd.Flags = DXGI_SWAP_CHAIN_FLAG_ALLOW_TEARING;
    Com<IDXGISwapChain1> sc;
    hr = factory2->CreateSwapChainForHwnd(dev, hwnd, &sd, nullptr, nullptr, &sc);
    if (FAILED(hr)) { say("CreateSwapChainForHwnd failed 0x%08lx", hr); return 4; }
    say("started: %dx%d at %ld,%ld%s", w, h, tr.left, tr.top, target ? " (a window)" : " (a monitor)");

    UINT interval = tearing ? 0 : 1, pflags = tearing ? DXGI_PRESENT_ALLOW_TEARING : 0;
    Com<ID3D11Texture2D> last;   // the desktop image, re-presented when nothing changed
    unsigned frames = 0, presented = 0;
    ULONGLONG t0 = GetTickCount64(), start = t0;
    int code = 0;
    while (!g_quit) {
        MSG msg;
        while (PeekMessageW(&msg, nullptr, 0, 0, PM_REMOVE)) {
            if (msg.message == WM_HOTKEY && msg.wParam == HOTKEY_ID) g_quit = true;
            TranslateMessage(&msg);
            DispatchMessageW(&msg);
        }
        if (g_quit) break;
        if (seconds > 0 && GetTickCount64() - start >= (ULONGLONG)(seconds * 1000)) break;
        RECT now{};
        if (!target_rect(target, fixed, &now)) { say("the target window closed"); break; }
        if (target && IsIconic(target)) { ShowWindow(hwnd, SW_HIDE); Sleep(50); continue; }
        int nw = now.right - now.left, nh = now.bottom - now.top;
        if (nw < 16 || nh < 16) { Sleep(50); continue; }
        LONG cx = (now.left + now.right) / 2, cy = (now.top + now.bottom) / 2;
        if (cx < d.desk.left || cx >= d.desk.right || cy < d.desk.top || cy >= d.desk.bottom) {
            say("the target moved to another monitor - restart the mirror there");
            code = 3;
            break;
        }
        if (nw != w || nh != h || now.left != tr.left || now.top != tr.top) {
            if (nw != w || nh != h) {
                last.reset();
                if (FAILED(sc->ResizeBuffers(0, nw, nh, DXGI_FORMAT_UNKNOWN, sd.Flags))) { say("ResizeBuffers failed"); code = 4; break; }
            }
            w = nw; h = nh; tr = now;
        }
        SetWindowPos(hwnd, HWND_TOPMOST, tr.left, tr.top, w, h, SWP_NOACTIVATE | SWP_SHOWWINDOW);
        Com<ID3D11Texture2D> back;
        sc->GetBuffer(0, __uuidof(ID3D11Texture2D), (void**)&back);
        Com<IDXGIResource> res;
        DXGI_OUTDUPL_FRAME_INFO fi{};
        hr = d.dup->AcquireNextFrame(16, &fi, &res);
        if (hr == DXGI_ERROR_WAIT_TIMEOUT) {
            if (last) { ctx->CopyResource(back, last); sc->Present(interval, pflags); ++presented; }
            continue;
        }
        if (hr == DXGI_ERROR_ACCESS_LOST) {
            // the desktop switched (fullscreen exclusive, UAC, resolution): re-open
            d.dup.reset();
            while (!g_quit && FAILED(d.output->DuplicateOutput(dev, &d.dup))) Sleep(200);
            continue;
        }
        if (FAILED(hr)) { say("AcquireNextFrame 0x%08lx", hr); code = 4; break; }
        Com<ID3D11Texture2D> tex;
        res->QueryInterface(__uuidof(ID3D11Texture2D), (void**)&tex);
        D3D11_BOX box{};
        box.left = (UINT)std::max<LONG>(0, tr.left - d.desk.left);
        box.top = (UINT)std::max<LONG>(0, tr.top - d.desk.top);
        box.right = (UINT)std::min<LONG>(d.desk.right - d.desk.left, tr.right - d.desk.left);
        box.bottom = (UINT)std::min<LONG>(d.desk.bottom - d.desk.top, tr.bottom - d.desk.top);
        box.front = 0;
        box.back = 1;
        if (!last) {
            D3D11_TEXTURE2D_DESC td{};
            back->GetDesc(&td);
            td.BindFlags = 0; td.MiscFlags = 0; td.CPUAccessFlags = 0; td.Usage = D3D11_USAGE_DEFAULT;
            dev->CreateTexture2D(&td, nullptr, &last);
        }
        if (box.right > box.left && box.bottom > box.top) {
            ctx->CopySubresourceRegion(back, 0, 0, 0, 0, tex, 0, &box);
            if (last) ctx->CopyResource(last, back);
        }
        d.dup->ReleaseFrame();
        sc->Present(interval, pflags);
        ++frames;
        ++presented;
        ULONGLONG t = GetTickCount64();
        if (t - t0 >= 2000) {
            say("%.1f captured/s  %.1f presented/s", frames * 1000.0 / (t - t0), presented * 1000.0 / (t - t0));
            frames = presented = 0;
            t0 = t;
        }
    }
    UnregisterHotKey(nullptr, HOTKEY_ID);
    say("closed");
    if (g_log) fclose(g_log);
    return code;
}
