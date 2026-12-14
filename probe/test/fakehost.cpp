// Smoke test: a fake ReShade host. Exports the registration entry points, a
// stub ImGui function table and a stub config reader, loads the add-on, fires
// present / effects / reshade_present events with a stub effect runtime
// (stub_runtime.h; effects state, back buffer size and capture_screenshot are
// real, everything else returns zero), draws the overlay through the stub
// table, clicks every button, checks the JSON, the on/off PNG (decoded with
// WIC), the clip request, the benchmark (request file and button) and the
// video memory lines (real DXGI and a stub through DLSS5ProbeTestVram), then
// shuts down. init_swapchain goes through a stub device (stub_device.h,
// gen_stub_device.py) with the LUID of this machine's first DXGI adapter.
// Technique enumeration is a stub: one technique, dlss5_feed.fx:DLSS5Feed,
// enabled while stub_rt.feed is set (the benchmark button needs it).
#include <Windows.h>
#include <wincodec.h>
#include <dxgi1_4.h>
#include <cstdio>
#include <cstring>
#include <ctime>
#include <string>
#include <vector>
#define ImTextureID ImU64
#include <imgui.h>
#include <reshade.hpp>
#include "stub_runtime.h"
#include "stub_device.h"
#pragma comment(lib, "winmm.lib")
#pragma comment(lib, "dxgi.lib")
#pragma comment(lib, "ole32.lib")
#pragma comment(lib, "windowscodecs.lib")
using namespace reshade; using namespace reshade::api;

// d3d11, a 40x30 b8g8r8a8_unorm back buffer, the LUID of DXGI adapter 0.
struct stub_dev : stub_device_base
{
    LUID luid = {};
    device_api get_api() const override { return device_api::d3d11; }
    resource_desc get_resource_desc(resource) const override
    {
        resource_desc d = {};
        d.type = resource_type::texture_2d;
        d.texture.width = 40; d.texture.height = 30; d.texture.format = format::b8g8r8a8_unorm;
        return d;
    }
    bool get_property(device_properties p, void *data) const override
    {
        if (p != device_properties::adapter_luid) return false;
        memcpy(data, &luid, sizeof(luid));
        return true;
    }
};
static stub_dev g_dev;
struct stub_sc : stub_swapchain_base
{
    device *get_device() override { return &g_dev; }
};
static stub_sc g_sc;

// Pixels: taken with effects on = (200, 4x, 50), off = (20, 4y, 220), alpha 0.
struct stub_rt : stub_runtime_base
{
    bool fx = true;
    uint32_t w = 40, h = 30;
    bool fail_off = false;      // capture fails while effects are off
    std::string set_log;        // '1' / '0' per set_effects_state call
    int captures = 0;
    bool feed = false;          // one enabled technique: dlss5_feed.fx:DLSS5Feed
    device *get_device() override { return &g_dev; }
    void enumerate_techniques(const char *, void (*cb)(effect_runtime *, effect_technique, void *), void *user) override
    {
        if (feed) cb(this, effect_technique{ 1 }, user);
    }
    bool get_technique_state(effect_technique) const override { return feed; }
    static void put(const char *s, char *out, size_t *n)
    {
        if (out && *n > strlen(s)) strcpy_s(out, *n, s);
        *n = strlen(s) + 1;
    }
    void get_technique_name(effect_technique, char *name, size_t *n) const override { put("DLSS5Feed", name, n); }
    void get_technique_effect_name(effect_technique, char *name, size_t *n) const override { put("dlss5_feed.fx", name, n); }
    bool get_effects_state() const override { return fx; }
    void set_effects_state(bool e) override { fx = e; set_log += e ? '1' : '0'; }
    void get_screenshot_width_and_height(uint32_t *ow, uint32_t *oh) const override { *ow = w; *oh = h; }
    bool capture_screenshot(void *pixels) override
    {
        ++captures;
        if (fail_off && !fx) return false;
        uint8_t *p = static_cast<uint8_t *>(pixels);
        for (uint32_t y = 0; y < h; ++y)
            for (uint32_t x = 0; x < w; ++x, p += 4)
            {
                p[0] = fx ? 200 : 20; p[1] = static_cast<uint8_t>(fx ? 4 * x : 4 * y); p[2] = fx ? 50 : 220; p[3] = 0;
            }
        return true;
    }
};

static stub_rt g_rt;
static void *g_cb[128] = {};
static void (*g_overlay)(effect_runtime *) = nullptr;
static imgui_function_table g_tab{};
static std::string g_lines;           // text the overlay drew this call
static const char *g_click = nullptr; // button label to "click"
static const char *g_type = nullptr;  // text to "type" into the note field
static int g_fail = 0;
static int g_vram_mode = 0;           // 0: the probe asks DXGI, 1: 7400 of 8000 MB

// The test seam the probe looks for in the ReShade module.
extern "C" __declspec(dllexport) bool DLSS5ProbeTestVram(uint64_t *used, uint64_t *budget)
{
    if (g_vram_mode != 1) return false;
    *used = 7400ULL * 1048576ULL; *budget = 8000ULL * 1048576ULL;
    return true;
}

// LUID of DXGI adapter 0, and whether DXGI reports a budget for it here.
static bool host_adapter(LUID &luid, bool &vram)
{
    vram = false;
    IDXGIFactory1 *f = nullptr; IDXGIAdapter1 *a = nullptr; IDXGIAdapter3 *a3 = nullptr;
    if (FAILED(CreateDXGIFactory1(IID_PPV_ARGS(&f)))) return false;
    bool ok = SUCCEEDED(f->EnumAdapters1(0, &a));
    if (ok) { DXGI_ADAPTER_DESC1 d = {}; ok = SUCCEEDED(a->GetDesc1(&d)); luid = d.AdapterLuid; }
    if (ok && SUCCEEDED(a->QueryInterface(IID_PPV_ARGS(&a3))))
    {
        DXGI_QUERY_VIDEO_MEMORY_INFO i = {};
        vram = SUCCEEDED(a3->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &i)) && i.Budget != 0;
        a3->Release();
    }
    if (a) a->Release();
    f->Release();
    return ok;
}

extern "C" __declspec(dllexport) bool ReShadeRegisterAddon(void *, uint32_t v) { printf("register api %u\n", v); return true; }
extern "C" __declspec(dllexport) void ReShadeUnregisterAddon(void *) { printf("unregister\n"); }
extern "C" __declspec(dllexport) void ReShadeRegisterEvent(addon_event ev, void *cb) { g_cb[(uint32_t)ev] = cb; }
extern "C" __declspec(dllexport) void ReShadeUnregisterEvent(addon_event ev, void *) { g_cb[(uint32_t)ev] = nullptr; }
extern "C" __declspec(dllexport) void ReShadeRegisterOverlay(const char *t, void (*cb)(effect_runtime *)) { printf("overlay registered: %s\n", t); g_overlay = cb; }
extern "C" __declspec(dllexport) void ReShadeUnregisterOverlay(const char *, void (*)(effect_runtime *)) { printf("overlay unregistered\n"); g_overlay = nullptr; }
extern "C" __declspec(dllexport) const imgui_function_table *ReShadeGetImGuiFunctionTable(uint32_t v) { return v == IMGUI_VERSION_NUM ? &g_tab : nullptr; }
extern "C" __declspec(dllexport) bool ReShadeGetConfigValue(void *, effect_runtime *, const char *sec, const char *key, char *v, size_t *n)
{
    if (strcmp(sec, "INPUT") || strcmp(key, "KeyEffects")) return false;
    const char s[] = "145,0,0,0";
    if (v && *n >= sizeof(s)) memcpy(v, s, sizeof(s));
    *n = sizeof(s) - 1;
    return true;
}

static void s_text(const char *t, const char *e) { g_lines.append(t, e ? e : t + strlen(t)); g_lines += '\n'; }
static bool s_button(const char *label, const ImVec2 &) { g_lines += "[" + std::string(label) + "]\n"; return g_click && !strcmp(label, g_click); }
static void s_sameline(float, float) {}
static void s_spacing() {}
static bool s_input(const char *label, char *buf, size_t n, ImGuiInputTextFlags, ImGuiInputTextCallback, void *)
{
    g_lines += "[" + std::string(label) + ": " + buf + "]\n";
    if (!g_type) return false;
    strncpy_s(buf, n, g_type, _TRUNCATE);
    return true;
}

static std::string read_file(const wchar_t *p)
{
    std::string s; FILE *f = nullptr;
    if (_wfopen_s(&f, p, L"rb") || !f) return s;
    char b[4096]; size_t k;
    while ((k = fread(b, 1, sizeof(b), f)) > 0) s.append(b, k);
    fclose(f);
    return s;
}
// The heartbeat is written on the probe's own thread: give it a moment.
static std::string read_json() { Sleep(60); return read_file(L"dlss5-probe.json"); }
static bool gone(const wchar_t *p) { return GetFileAttributesW(p) == INVALID_FILE_ATTRIBUTES; }
static void write_file(const wchar_t *p, const std::string &s)
{
    FILE *f = nullptr;
    if (_wfopen_s(&f, p, L"wb") || !f) return;
    fwrite(s.data(), 1, s.size(), f);
    fclose(f);
}
// The number after "key": in j, searching from `from`; -1e9 when absent.
static double num(const std::string &j, const char *key, size_t from = 0)
{
    const size_t p = j.find(key, from);
    if (p == std::string::npos) return -1e9;
    const size_t c = j.find(':', p);
    return c == std::string::npos ? -1e9 : atof(j.c_str() + c + 1);
}
static void expect(bool ok, const char *what) { printf("%s: %s\n", ok ? "PASS" : "FAIL", what); if (!ok) ++g_fail; }
static bool has(const char *s) { return g_lines.find(s) != std::string::npos; }
static void draw(const char *click, const char *type)
{
    g_lines.clear(); g_click = click; g_type = type;
    g_overlay(&g_rt);
    g_click = g_type = nullptr;
}

// Decodes a PNG with WIC into RGBA8.
static bool decode_png(const std::wstring &path, UINT &w, UINT &h, std::vector<uint8_t> &px)
{
    IWICImagingFactory *f = nullptr; IWICBitmapDecoder *d = nullptr; IWICBitmapFrameDecode *fr = nullptr; IWICFormatConverter *c = nullptr;
    bool ok = SUCCEEDED(CoCreateInstance(CLSID_WICImagingFactory, nullptr, CLSCTX_INPROC_SERVER, IID_PPV_ARGS(&f)))
        && SUCCEEDED(f->CreateDecoderFromFilename(path.c_str(), nullptr, GENERIC_READ, WICDecodeMetadataCacheOnDemand, &d))
        && SUCCEEDED(d->GetFrame(0, &fr)) && SUCCEEDED(fr->GetSize(&w, &h))
        && SUCCEEDED(f->CreateFormatConverter(&c))
        && SUCCEEDED(c->Initialize(fr, GUID_WICPixelFormat32bppRGBA, WICBitmapDitherTypeNone, nullptr, 0, WICBitmapPaletteTypeCustom));
    if (ok) { px.resize(size_t(w) * h * 4); ok = SUCCEEDED(c->CopyPixels(nullptr, w * 4, static_cast<UINT>(px.size()), px.data())); }
    if (c) c->Release(); if (fr) fr->Release(); if (d) d->Release(); if (f) f->Release();
    return ok;
}
static bool px_is(const std::vector<uint8_t> &px, UINT w, UINT x, UINT y, int r, int g, int b)
{
    const uint8_t *p = px.data() + (size_t(y) * w + x) * 4;
    return p[0] == r && p[1] == g && p[2] == b;
}

int wmain(int argc, wchar_t **argv)
{
    if (argc < 2) return 2;
    wchar_t dir[MAX_PATH]; GetModuleFileNameW(nullptr, dir, MAX_PATH); *wcsrchr(dir, L'\\') = 0; SetCurrentDirectoryW(dir);
    SetEnvironmentVariableW(L"USERPROFILE", dir);   // screenshots land in test\Pictures\DLSS5-Autopilot
    CoInitializeEx(nullptr, COINIT_MULTITHREADED);
    g_tab.TextUnformatted = s_text; g_tab.Button = s_button; g_tab.SameLine = s_sameline;
    g_tab.Spacing = s_spacing; g_tab.InputText = s_input;

    // The work area the bench file reports: no dlss5-feed.cfg here, so
    // OptiScaler.ini's WorkingScale, written with a locale comma, read at load.
    DeleteFileW(L"dlss5-feed.cfg");
    write_file(L"OptiScaler.ini", "[DLSSNR]\r\nEnabled=true\r\nWorkingScale = 0,7\r\n");

    HMODULE a = LoadLibraryW(argv[1]); if (!a) { printf("load failed %lu\n", GetLastError()); return 1; }
    printf("NAME=%s\n", *reinterpret_cast<const char **>(GetProcAddress(a, "NAME")));
    auto init = reinterpret_cast<bool(*)(HMODULE, HMODULE)>(GetProcAddress(a, "AddonInit"));
    auto uninit = reinterpret_cast<void(*)(HMODULE, HMODULE)>(GetProcAddress(a, "AddonUninit"));
    if (!init(a, GetModuleHandleW(nullptr))) { printf("AddonInit false\n"); return 1; }
    auto rt_init = reinterpret_cast<void(*)(effect_runtime *)>(g_cb[(uint32_t)addon_event::init_effect_runtime]);
    auto rt_destroy = reinterpret_cast<void(*)(effect_runtime *)>(g_cb[(uint32_t)addon_event::destroy_effect_runtime]);
    auto present = reinterpret_cast<void(*)(command_queue *, swapchain *, const rect *, const rect *, uint32_t, const rect *)>(g_cb[(uint32_t)addon_event::present]);
    auto rpresent = reinterpret_cast<void(*)(effect_runtime *)>(g_cb[(uint32_t)addon_event::reshade_present]);
    auto begin = reinterpret_cast<void(*)(effect_runtime *, command_list *, resource_view, resource_view)>(g_cb[(uint32_t)addon_event::reshade_begin_effects]);
    auto finish = reinterpret_cast<void(*)(effect_runtime *, command_list *, resource_view, resource_view)>(g_cb[(uint32_t)addon_event::reshade_finish_effects]);
    printf("callbacks: %d %d %d %d %d %d %d overlay %d\n", !!g_cb[(uint32_t)addon_event::init_swapchain], !!present, !!rpresent, !!begin, !!finish, !!rt_init, !!rt_destroy, !!g_overlay);
    if (!g_overlay) return 1;
    bool host_vram = false;
    expect(host_adapter(g_dev.luid, host_vram), "host found DXGI adapter 0");
    printf("host DXGI budget known: %d\n", host_vram);
    auto init_sc = reinterpret_cast<void(*)(swapchain *, bool)>(g_cb[(uint32_t)addon_event::init_swapchain]);
    rt_init(&g_rt);
    init_sc(&g_sc, false);

    // ReShade's order inside one Present: present event, effects (when on),
    // overlay, reshade_present.
    auto frame = [&](bool overlay, const char *click) {
        present(nullptr, nullptr, nullptr, nullptr, 0, nullptr);
        if (g_rt.fx) { begin(&g_rt, nullptr, {0}, {0}); finish(&g_rt, nullptr, {0}, {0}); }
        if (overlay) { g_lines.clear(); g_click = click; g_overlay(&g_rt); g_click = nullptr; }
        rpresent(&g_rt);
    };
    timeBeginPeriod(1);
    auto run = [&](double seconds, bool fx) {
        g_rt.fx = fx;
        LARGE_INTEGER f, t0, t; QueryPerformanceFrequency(&f); QueryPerformanceCounter(&t0);
        int n = 0;
        do {
            present(nullptr, nullptr, nullptr, nullptr, 0, nullptr);
            if (fx) { begin(&g_rt, nullptr, {0}, {0}); Sleep(4); finish(&g_rt, nullptr, {0}, {0}); }
            rpresent(&g_rt);
            Sleep(12); ++n; QueryPerformanceCounter(&t);
        } while ((t.QuadPart - t0.QuadPart) < static_cast<LONGLONG>(f.QuadPart * seconds));
        return n;
    };
    printf("frames with effects=%d\n", run(2.3, true));
    draw(nullptr, nullptr);
    printf("-- overlay (effects on only)\n%s", g_lines.c_str());
    expect(has("Effects: on, ran on 120 of the last 120 frames"), "effects on, ran on 120 of 120");
    expect(has("press Scroll Lock for a few seconds"), "toggle key hint from KeyEffects");
    expect(has("[on/off screenshot]") && has("[record 20 s clip]"), "screenshot and clip buttons drawn");
    expect(has("[works]") && has("[does not work]") && has("[note (optional): "), "verdict labels lower case");
    expect(!has("benchmark 60 s]") && has("DLSS 5 feed technique: none enabled"),
        "no benchmark button without a DLSS 5 feed technique enabled");

    printf("frames without effects=%d\n", run(2.3, false));
    draw(nullptr, nullptr);
    printf("-- overlay (after effects off)\n%s", g_lines.c_str());
    expect(has("Effects cost: "), "effects cost line");
    expect(has("Effects: off, ran on 0 of the last 120 frames"), "effects off, ran on 0 of 120");
    std::string j = read_json();
    const size_t c = j.find("\"effects_cost_ms\": ");
    const double cost = c == std::string::npos ? -1.0 : atof(j.c_str() + c + 19);
    printf("effects_cost_ms=%.3f (expected about 4)\n", cost);
    expect(cost > 2.5 && cost < 6.0, "effects_cost_ms near the 4 ms injected");
    expect(j.find("\"user_verdict\"") == std::string::npos, "no user_verdict before a click");
    expect(j.find("\"api\": \"d3d11\"") != std::string::npos
        && j.find("\"back_buffer\": {\"width\": 40, \"height\": 30, \"format\": 87, \"format_name\": \"b8g8r8a8_unorm\"}") != std::string::npos,
        "init_swapchain: api and back buffer in the JSON");
    expect(j.find("\"bench_state\": \"idle\"") != std::string::npos && j.find("\"bench_msg\": \"\"") != std::string::npos,
        "bench_state idle, bench_msg empty");
    expect((j.find("\"vram_used_mb\": ") != std::string::npos && j.find("\"vram_budget_mb\": ") != std::string::npos) == host_vram,
        "VRAM fields present exactly when DXGI reports a budget here");
    if (host_vram)
    {
        printf("real VRAM: %.0f of %.0f MB\n", num(j, "\"vram_used_mb\""), num(j, "\"vram_budget_mb\""));
        expect(num(j, "\"vram_budget_mb\"") > 0 && num(j, "\"vram_used_mb\"") >= 0, "real VRAM numbers");
        expect(has("VRAM: ") && has(" GB budget"), "VRAM line drawn");
    }

    g_vram_mode = 1;
    run(1.1, false);
    draw(nullptr, nullptr);
    j = read_json();
    expect(j.find("\"vram_used_mb\": 7400,") != std::string::npos && j.find("\"vram_budget_mb\": 8000,") != std::string::npos,
        "stub VRAM 7400 of 8000 MB in the JSON");
    expect(has("VRAM: 7.2 of 7.8 GB budget"), "stub VRAM line");
    expect(has("Near the VRAM limit - a lower work area or another route may help"), "VRAM warning over 90 %");
    g_vram_mode = 0;

    draw("works", "fps ok \"quoted\" \\ tab\t");   // click + type in the same frame
    j = read_json();
    expect(j.find("\"reason\": \"user_verdict\"") != std::string::npos, "verdict write is immediate");
    expect(j.find("\"user_verdict\": \"works\"") != std::string::npos, "user_verdict works");
    expect(j.find("\"user_note\": \"fps ok \\\"quoted\\\" \\\\ tab\\u0009\"") != std::string::npos, "note escaped");
    expect(j.find("\"user_verdict_utc\": \"20") != std::string::npos, "user_verdict_utc");
    printf("-- overlay (after Works)\n%s", g_lines.c_str());

    draw("does not work", nullptr);
    draw(nullptr, nullptr);
    expect(has("Saved: does not work at"), "overlay shows saved answer");

    // ---- on/off screenshot ----
    // Runs frames with the overlay drawn until the worker reports; the saved path or "".
    auto shoot = [&]() -> std::wstring {
        frame(true, "on/off screenshot");
        for (int i = 0; i < 400; ++i)
        {
            frame(true, nullptr);
            const size_t p = g_lines.find("Screenshot saved: ");
            if (p != std::string::npos)
            {
                const std::string s = g_lines.substr(p + 18, g_lines.find('\n', p) - p - 18);
                wchar_t w[MAX_PATH] = {};
                MultiByteToWideChar(CP_UTF8, 0, s.c_str(), -1, w, MAX_PATH);
                return w;
            }
            if (has("Screenshot failed")) return {};
            Sleep(5);
        }
        return {};
    };
    UINT pw = 0, ph = 0; std::vector<uint8_t> px;

    // 1: effects on at the click, 4:3 -> side by side
    g_rt.fx = true; g_rt.w = 40; g_rt.h = 30; g_rt.set_log.clear(); g_rt.captures = 0;
    std::wstring png = shoot();
    printf("-- overlay (after screenshot 1)\n%s", g_lines.c_str());
    expect(!png.empty() && png.find(L"\\Pictures\\DLSS5-Autopilot\\fakehost") != std::wstring::npos, "screenshot 1 saved under Pictures\\DLSS5-Autopilot");
    expect(g_rt.fx && g_rt.set_log == "01" && g_rt.captures == 2, "screenshot 1: one off, one restore, two captures, effects on again");
    expect(decode_png(png, pw, ph, px) && pw == 80 && ph == 30, "screenshot 1 PNG is 2x width (80x30)");
    expect(px.size() == size_t(pw) * ph * 4 && px_is(px, pw, 30, 20, 200, 120, 50) && px_is(px, pw, 70, 20, 20, 80, 220),
        "screenshot 1: left = effects on, right = effects off");
    expect(px.size() == size_t(pw) * ph * 4 && px_is(px, pw, 2, 2, 0, 0, 0) && px_is(px, pw, 4, 5, 255, 255, 255), "screenshot 1: 'on' label drawn");

    // 2: effects off at the click, wider than 1.6:1 -> on over off, state stays off
    g_rt.fx = false; g_rt.w = 64; g_rt.h = 24; g_rt.set_log.clear(); g_rt.captures = 0;
    png = shoot();
    expect(!png.empty(), "screenshot 2 saved");
    expect(!g_rt.fx && g_rt.set_log == "10" && g_rt.captures == 2, "screenshot 2: effects off again afterwards");
    expect(decode_png(png, pw, ph, px) && pw == 64 && ph == 48, "screenshot 2 PNG is on over off (64x48)");
    expect(px.size() == size_t(pw) * ph * 4 && px_is(px, pw, 30, 15, 200, 120, 50) && px_is(px, pw, 30, 40, 20, 64, 220),
        "screenshot 2: top = effects on, bottom = effects off");

    // 3: the effects-off capture fails -> effects on again, failure shown
    g_rt.fx = true; g_rt.w = 40; g_rt.h = 30; g_rt.fail_off = true; g_rt.set_log.clear();
    png = shoot();
    expect(png.empty() && has("Screenshot failed: ReShade could not read the back buffer"), "screenshot 3 failure shown");
    expect(g_rt.fx && g_rt.set_log == "01", "screenshot 3: effects restored after the failure");
    g_rt.fail_off = false;

    // ---- clip request ----
    DeleteFileW(L"dlss5-clip-request.json");
    frame(true, "record 20 s clip");
    const std::string req = read_file(L"dlss5-clip-request.json");
    printf("clip request: %s", req.c_str());
    const size_t u = req.find("\"utc\": ");
    const long long utc = u == std::string::npos ? 0 : _atoi64(req.c_str() + u + 7);
    const long long now_s = static_cast<long long>(time(nullptr));
    expect(req.find("\"seconds\": 20,") != std::string::npos && utc >= now_s - 5 && utc <= now_s, "clip request JSON: seconds 20, utc now");
    expect(GetFileAttributesW(L"dlss5-clip-request.json.tmp") == INVALID_FILE_ATTRIBUTES, "no clip request temp file left");
    expect(has("Clip requested - the Autopilot window records it"), "clip requested line");
    Sleep(5200); frame(true, nullptr);
    expect(has("Autopilot is not running - start it to record"), "unclaimed request after 5 s: not running");
    frame(true, "record 20 s clip");
    DeleteFileW(L"dlss5-clip-request.json");   // the Autopilot watcher takes it
    Sleep(5200); frame(true, nullptr);
    expect(has("Clip requested") && !has("not running"), "claimed request after 5 s: still requested");

    // ---- benchmark ----
    // One frame as ReShade runs it, effects (4 ms) only while the runtime has them on.
    auto bframe = [&](const char *click) {
        present(nullptr, nullptr, nullptr, nullptr, 0, nullptr);
        if (g_rt.fx) { begin(&g_rt, nullptr, {0}, {0}); Sleep(4); finish(&g_rt, nullptr, {0}, {0}); }
        g_lines.clear(); g_click = click; g_overlay(&g_rt); g_click = nullptr;
        rpresent(&g_rt);
        Sleep(12);
    };
    auto bframes = [&](double seconds) {
        LARGE_INTEGER f, t0, t; QueryPerformanceFrequency(&f); QueryPerformanceCounter(&t0);
        do { bframe(nullptr); QueryPerformanceCounter(&t); } while ((t.QuadPart - t0.QuadPart) < static_cast<LONGLONG>(f.QuadPart * seconds));
    };
    const wchar_t *BENCH_REQ = L"dlss5-bench-request.json", *BENCH_OUT = L"dlss5-bench.json";
    DeleteFileW(BENCH_OUT);
    char rq[96];

    // A leftover request (300 s old) is deleted and ignored.
    snprintf(rq, sizeof(rq), "{\"seconds\": 10, \"utc\": %lld}", static_cast<long long>(time(nullptr)) - 300);
    write_file(BENCH_REQ, rq);
    bframes(1.2);
    j = read_json();
    expect(gone(BENCH_REQ) && j.find("\"bench_state\": \"idle\"") != std::string::npos && gone(BENCH_OUT), "stale request deleted and ignored");

    // A fresh request asking for 5 s is refused with a reason.
    snprintf(rq, sizeof(rq), "{\"seconds\": 5, \"utc\": %lld}", static_cast<long long>(time(nullptr)));
    write_file(BENCH_REQ, rq);
    bframes(1.2);
    j = read_json();
    expect(gone(BENCH_REQ) && j.find("\"bench_state\": \"failed\"") != std::string::npos
        && j.find("\"bench_msg\": \"the request asks for 5 s; 10 to 300 s are allowed\"") != std::string::npos,
        "5 s request refused with its reason");

    // 10 s: 5 s on, 5 s off, 3 s measured in each.
    g_rt.fx = true; g_rt.set_log.clear();
    snprintf(rq, sizeof(rq), "{\"seconds\": 10, \"utc\": %lld}\n", static_cast<long long>(time(nullptr)));
    write_file(BENCH_REQ, rq);
    bframes(1.2);
    j = read_json();
    expect(gone(BENCH_REQ) && j.find("\"bench_state\": \"running_on\"") != std::string::npos, "request taken, effects-on half running");
    expect(has("Benchmark: effects on, ") && has(" s left"), "overlay: benchmark time left");
    {
        LARGE_INTEGER f, t0, t; QueryPerformanceFrequency(&f); QueryPerformanceCounter(&t0);
        do { bframe(nullptr); QueryPerformanceCounter(&t); }
        while (gone(BENCH_OUT) && read_file(L"dlss5-probe.json").find("\"bench_state\": \"failed\"") == std::string::npos
               && (t.QuadPart - t0.QuadPart) < f.QuadPart * 14);
    }
    bframes(1.1);   // the next heartbeat
    const std::string bj = read_file(BENCH_OUT);
    printf("bench: %s", bj.c_str());
    j = read_json();
    expect(j.find("\"bench_state\": \"done\"") != std::string::npos && j.find("\"bench_msg\": \"\"") != std::string::npos,
        "heartbeat: bench_state done");
    expect(g_rt.fx && g_rt.set_log == "01", "benchmark: effects off for the second half, then on again");
    const char *order[] = { "{\"probe\": \"dlss5-probe\"", "\"probe_version\": \"0.4.0\"", "\"utc\": ", "\"api\": \"d3d11\"",
        "\"width\": 40", "\"height\": 30", "\"seconds\": 10", "\"on\": {\"frames\": ", "\"avg_ms\": ", "\"p1_low_ms\": ",
        "\"off\": {\"frames\": ", "\"avg_ms\": ", "\"p1_low_ms\": ", "\"feed_technique\": \"\"", "\"exe\": \"fakehost" };
    size_t at = 0; bool in_order = !bj.empty();
    for (const char *k : order) { const size_t p = bj.find(k, at); if (p == std::string::npos) { in_order = false; printf("missing after %zu: %s\n", at, k); break; } at = p + 1; }
    expect(in_order, "dlss5-bench.json keys and order");
    const size_t pwa = bj.find(", \"work_area\": 70}");
    expect(pwa != std::string::npos && bj.find("\"exe\": \"fakehost") < pwa,"work_area 70 from OptiScaler.ini's WorkingScale = 0,7");
    DeleteFileW(L"OptiScaler.ini");
    const size_t pon = bj.find("\"on\": {"), poff = bj.find("\"off\": {");
    const double on_n = num(bj, "\"frames\"", pon), off_n = num(bj, "\"frames\"", poff);
    const double on_avg = num(bj, "\"avg_ms\"", pon), off_avg = num(bj, "\"avg_ms\"", poff);
    const double on_p1 = num(bj, "\"p1_low_ms\"", pon), off_p1 = num(bj, "\"p1_low_ms\"", poff);
    const double butc = num(bj, "\"utc\"");
    printf("on %.0f frames %.3f ms (1%% low %.3f), off %.0f frames %.3f ms (1%% low %.3f)\n", on_n, on_avg, on_p1, off_n, off_avg, off_p1);
    expect(on_n > 100 && off_n > 100 && on_n < 300 && off_n < 300, "about 3 s of frames measured in each half");
    expect(on_avg - off_avg > 2.5 && on_avg - off_avg < 6.0, "on minus off near the 4 ms injected");
    expect(on_p1 >= on_avg && off_p1 >= off_avg, "1% low is not below the average");
    expect(butc > static_cast<double>(time(nullptr)) - 30 && butc <= static_cast<double>(time(nullptr)), "utc is now, unix seconds");
    expect(gone(L"dlss5-bench.json.tmp") && gone(BENCH_REQ), "no bench temp or request left");
    bframe(nullptr);
    expect(has("Benchmark: effects on ") && has("1% low"), "overlay: benchmark result line");

    // The button is there once a feed technique is enabled (the next tick reads it).
    g_rt.feed = true;
    bframes(1.1);
    bframe(nullptr);
    expect(has("[benchmark 60 s]") && has("DLSS 5 feed technique: dlss5_feed.fx:DLSS5Feed"),
        "benchmark button drawn with the feed technique enabled");
    j = read_json();
    expect(j.find("\"techniques_enabled\": [\"dlss5_feed.fx:DLSS5Feed\"]") != std::string::npos,
        "heartbeat lists the feed technique");

    // The button, then the runtime goes away 1 s in: effects state put back.
    g_rt.fx = false; g_rt.set_log.clear();
    bframe("benchmark 60 s");
    bframes(1.0);
    expect(g_rt.fx, "button: benchmark switched effects on");
    rt_destroy(&g_rt);
    j = read_json();
    expect(!g_rt.fx && g_rt.set_log == "10", "runtime destroyed mid-benchmark: effects off again");
    expect(j.find("\"bench_state\": \"failed\"") != std::string::npos
        && j.find("\"bench_msg\": \"the effect runtime went away\"") != std::string::npos, "bench failed: runtime went away");

    // A benchmark still running at unload: effects state put back.
    rt_init(&g_rt);
    g_rt.fx = false; g_rt.set_log.clear();
    bframe("benchmark 60 s");
    expect(g_rt.fx, "second button benchmark running");
    uninit(a, GetModuleHandleW(nullptr));
    timeEndPeriod(1);
    expect(!g_rt.fx && g_rt.set_log == "10", "unloaded mid-benchmark: effects off again");
    j = read_json();
    expect(j.find("\"bench_msg\": \"the add-on was unloaded\"") != std::string::npos, "bench failed: add-on unloaded");
    expect(j.find("\"reason\": \"shutdown\"") != std::string::npos && j.find("\"user_verdict\": \"not_working\"") != std::string::npos,
        "shutdown keeps not_working");
    expect(j.find("fps ok") != std::string::npos, "shutdown keeps the note");
    expect(!g_overlay, "overlay unregistered");
    printf("%s (%d failed)\n", g_fail ? "FAILED" : "ALL PASS", g_fail);
    return g_fail ? 1 : 0;
}
