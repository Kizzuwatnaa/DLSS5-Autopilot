// dlss5-probe: a tiny ReShade add-on that proves frames were presented and
// effects ran. Writes dlss5-probe.json next to the game exe about once a
// second and on shutdown. On request from its overlay tab it also writes an
// on/off screenshot PNG (Pictures\DLSS5-Autopilot) and dlss5-clip-request.json
// next to the exe. A benchmark (overlay button, there while a DLSS 5 feed
// technique is enabled, or dlss5-bench-request.json next to the exe) times
// frames with effects on, then off, and writes dlss5-bench.json. Video memory
// use comes from DXGI (system dxgi.dll, loaded at run time). No network, no
// registry. The JSON heartbeat is written on a thread of its own.
// ReShade headers: crosire/reshade v6.8.0 (BSD-3-Clause), third_party/reshade.
// PNG encoder: nothings/stb stb_image_write.h v1.19 (public domain / MIT),
// third_party/stb, memory only (STBI_WRITE_NO_STDIO).

#define WIN32_LEAN_AND_MEAN
#define NOMINMAX
#include <Windows.h>
// ImGui comes from ReShade's function table (reshade_overlay.hpp); imgui.h is
// v1.92.5-docking (IMGUI_VERSION_NUM 19250), headers only, nothing linked.
#define ImTextureID ImU64
#include <imgui.h>
#include <reshade.hpp>
#include <dxgi1_4.h>     // interfaces only; dxgi.dll is loaded at run time
#include <algorithm>
#include <string>
#include <vector>
#include <cstdio>
#include <cstring>
#include <cstdarg>
#include <cmath>
#include <cstdlib>
#pragma warning(push, 0)
#define STB_IMAGE_WRITE_IMPLEMENTATION
#define STB_IMAGE_WRITE_STATIC
#define STBI_WRITE_NO_STDIO
#define STBIW_ASSERT(x) ((void)0)
#include <stb_image_write.h>
#pragma warning(pop)

#include "probe_version.h"

using namespace reshade::api;

extern "C" __declspec(dllexport) const char *NAME = "dlss5-probe";
extern "C" __declspec(dllexport) const char *DESCRIPTION =
    "DLSS5-Autopilot probe: writes dlss5-probe.json (presents, effects, techniques).";

namespace
{
    SRWLOCK g_lock = SRWLOCK_INIT;
    bool g_registered = false;

    wchar_t g_exe[MAX_PATH * 2] = {};
    wchar_t g_out[MAX_PATH * 2] = {};
    wchar_t g_tmp[MAX_PATH * 2] = {};
    std::string g_exe_utf8;
    wchar_t g_clip[MAX_PATH * 2] = {};
    wchar_t g_clip_tmp[MAX_PATH * 2] = {};

    LARGE_INTEGER g_freq = {};
    LONGLONG g_last_present_qpc = 0;
    LONGLONG g_last_write_qpc = 0;

    const char *g_api = "unknown";
    uint32_t g_bb_w = 0, g_bb_h = 0, g_bb_fmt = 0;
    uint64_t g_swapchains_inited = 0;
    uint64_t g_presents = 0;
    uint64_t g_reshade_presents = 0;
    long g_runtimes = 0;
    uint64_t g_runtimes_total = 0;
    uint64_t g_effect_frames = 0;      // reshade_finish_effects calls
    bool g_in_effects = false;
    double g_last_ms = 0.0;
    double g_window_ms_sum = 0.0;
    uint64_t g_window_frames = 0;
    double g_avg_ms = 0.0;

    effect_runtime *g_runtime = nullptr;   // last seen live runtime
    std::vector<std::string> g_enabled;    // enabled technique names ("effect:technique")
    uint32_t g_techniques_total = 0;
    bool g_techniques_known = false;

    std::string g_started_utc, g_last_present_utc;

    // Per-frame samples: Present-to-Present ms and whether effects ran in the
    // frame that interval belongs to (ReShade renders effects inside Present,
    // so frame N's effects land in the interval ending at Present N+1).
    struct sample { LONGLONG qpc; float ms; bool fx; };
    constexpr uint32_t RING = 1024;
    sample g_ring[RING] = {};
    uint64_t g_ring_n = 0;
    bool g_fx_this_frame = false;   // finish_effects seen since the last reshade_present
    bool g_fx_prev_frame = false;   // the frame whose interval the next Present closes

    // The person's answer from the overlay ("works" / "not_working").
    std::string g_verdict, g_verdict_utc, g_note;
    char g_note_buf[160] = {};

    // On/off screenshot. The phases run on the render thread inside the
    // overlay callback, where this frame's effects are done and the overlay is
    // not drawn into the back buffer yet. g_shot_busy / g_shot_msg are shared
    // with the PNG worker thread and guarded by g_lock.
    enum shot_phase_t { SHOT_IDLE, SHOT_ON, SHOT_OFF };
    shot_phase_t g_shot = SHOT_IDLE;
    effect_runtime *g_shot_rt = nullptr;
    bool g_shot_prev = false;          // effects state before the click
    uint32_t g_shot_frames = 0;        // frames spent in the current phase
    uint32_t g_shot_w = 0, g_shot_h = 0;
    std::vector<uint8_t> g_shot_on, g_shot_off;
    bool g_shot_busy = false;          // PNG worker running
    std::string g_shot_msg;

    // Clip request: when it was written (QPC) or 0, and a failure text.
    LONGLONG g_clip_qpc = 0;
    std::string g_clip_err;

    // Benchmark: half the time with effects on, half off, the first 2 s after
    // each switch skipped. g_bench_rt / g_bench_prev are render-thread state;
    // everything else is guarded by g_lock (on_present collects the samples).
    wchar_t g_bench_req[MAX_PATH * 2] = {};
    wchar_t g_bench_out[MAX_PATH * 2] = {};
    wchar_t g_bench_tmp[MAX_PATH * 2] = {};
    enum bench_state_t { BENCH_IDLE, BENCH_ON, BENCH_OFF, BENCH_DONE, BENCH_FAILED };
    bench_state_t g_bench = BENCH_IDLE;
    std::string g_bench_msg;           // failure reason, or the result line when done
    effect_runtime *g_bench_rt = nullptr;
    bool g_bench_prev = false;         // effects state before the benchmark
    uint32_t g_bench_seconds = 0;
    LONGLONG g_bench_phase_qpc = 0;    // when the current half started
    std::vector<float> g_bench_on, g_bench_off;
    uint32_t g_bench_on_fx = 0, g_bench_off_fx = 0;   // samples whose frame ran effects
    LONGLONG g_bench_poll_qpc = 0;     // last look for a request file

    // Video memory of the adapter the game renders on (DXGI, per process).
    // Absent from the JSON and the overlay when unknown.
    LUID g_luid = {};
    bool g_luid_known = false;
    bool g_vram_known = false;
    uint64_t g_vram_used = 0, g_vram_budget = 0;
    IDXGIAdapter3 *g_adapter = nullptr;   // cached; never released (see vram_update)
    LUID g_adapter_luid = {};
    bool g_adapter_tried = false;         // for g_adapter_luid

    struct stats_t
    {
        uint32_t n120 = 0, fx120 = 0;   // frames / frames with effects, last 120
        uint32_t n2s = 0; double avg2s = 0.0;
        uint32_t on_n = 0, off_n = 0; bool cost_known = false; double cost = 0.0;
    };

    // Caller holds g_lock.
    stats_t stats(LONGLONG now)
    {
        stats_t r;
        const uint64_t n = g_ring_n < RING ? g_ring_n : RING;
        double on_sum = 0.0, off_sum = 0.0, sum2s = 0.0;
        for (uint64_t i = 0; i < n; ++i)
        {
            const sample &x = g_ring[(g_ring_n - 1 - i) % RING];
            if (i < 120) { ++r.n120; if (x.fx) ++r.fx120; }
            if (now - x.qpc <= 2 * g_freq.QuadPart) { ++r.n2s; sum2s += x.ms; }
            if (x.fx) { ++r.on_n; on_sum += x.ms; } else { ++r.off_n; off_sum += x.ms; }
        }
        if (r.n2s) r.avg2s = sum2s / r.n2s;
        if (r.on_n >= 30 && r.off_n >= 30)
        {
            r.cost_known = true;
            r.cost = on_sum / r.on_n - off_sum / r.off_n;
        }
        return r;
    }

    std::string utc_now()
    {
        SYSTEMTIME st; GetSystemTime(&st);
        char b[32];
        snprintf(b, sizeof(b), "%04u-%02u-%02uT%02u:%02u:%02u.%03uZ",
            st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond, st.wMilliseconds);
        return b;
    }

    std::string utf8(const wchar_t *w)
    {
        int n = WideCharToMultiByte(CP_UTF8, 0, w, -1, nullptr, 0, nullptr, nullptr);
        if (n <= 1) return {};
        std::string s(static_cast<size_t>(n - 1), '\0');
        WideCharToMultiByte(CP_UTF8, 0, w, -1, s.data(), n, nullptr, nullptr);
        return s;
    }

    void json_str(std::string &o, const std::string &s)
    {
        o += '"';
        for (unsigned char c : s)
        {
            if (c == '"' || c == '\\') { o += '\\'; o += static_cast<char>(c); }
            else if (c < 0x20) { char b[8]; snprintf(b, sizeof(b), "\\u%04x", c); o += b; }
            else o += static_cast<char>(c);
        }
        o += '"';
    }

    const char *api_name(device_api a)
    {
        switch (a)
        {
        case device_api::d3d9: return "d3d9";
        case device_api::d3d10: return "d3d10";
        case device_api::d3d11: return "d3d11";
        case device_api::d3d12: return "d3d12";
        case device_api::opengl: return "opengl";
        case device_api::vulkan: return "vulkan";
        default: return "unknown";
        }
    }

    const char *format_name(uint32_t f)
    {
        switch (f)
        {
        case 10: return "r16g16b16a16_float";
        case 24: return "r10g10b10a2_unorm";
        case 26: return "r11g11b10_float";
        case 28: return "r8g8b8a8_unorm";
        case 29: return "r8g8b8a8_unorm_srgb";
        case 85: return "b5g6r5_unorm";
        case 87: return "b8g8r8a8_unorm";
        case 88: return "b8g8r8x8_unorm";
        case 91: return "b8g8r8a8_unorm_srgb";
        case 93: return "b8g8r8x8_unorm_srgb";
        default: return nullptr;
        }
    }

    const char *bench_state_name()
    {
        switch (g_bench)
        {
        case BENCH_ON: return "running_on";
        case BENCH_OFF: return "running_off";
        case BENCH_DONE: return "done";
        case BENCH_FAILED: return "failed";
        default: return "idle";
        }
    }

    // Temp file, then MoveFileExW REPLACE, so a reader never sees a half file.
    // No MOVEFILE_WRITE_THROUGH: the reader is on the same machine and reads
    // the cache; a flush to disk only made the writer wait.
    bool write_atomic(const wchar_t *path, const wchar_t *tmp, const std::string &text)
    {
        if (path[0] == L'\0') return false;
        HANDLE h = CreateFileW(tmp, GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (h == INVALID_HANDLE_VALUE) return false;
        DWORD wr = 0;
        const BOOL ok = WriteFile(h, text.data(), static_cast<DWORD>(text.size()), &wr, nullptr) && wr == text.size();
        CloseHandle(h);
        if (ok && MoveFileExW(tmp, path, MOVEFILE_REPLACE_EXISTING)) return true;
        DeleteFileW(tmp);
        return false;
    }

    // ---- heartbeat writer ----

    // dlss5-probe.json is written on a thread of its own: the render thread
    // only builds the text under g_lock and leaves it here, so no file call
    // lands inside the frame times the probe and the benchmark measure.
    // One slot - a newer text replaces one not written yet. Lock order:
    // g_lock, then g_hb_lock; the writer takes g_hb_lock and g_hb_io only.
    SRWLOCK g_hb_lock = SRWLOCK_INIT;   // g_hb_text, g_hb_seq
    SRWLOCK g_hb_io = SRWLOCK_INIT;     // held around every write of the file
    std::string g_hb_text;
    uint64_t g_hb_seq = 0;              // texts posted
    uint64_t g_hb_done = 0;             // the newest one written (under g_hb_io)
    HANDLE g_hb_event = nullptr;        // auto-reset: something was posted
    volatile LONG g_hb_stop = 0;        // AddonUninit writes the last one itself
    volatile LONG g_hb_alive = 0;       // the writer thread is running

    // Writes the newest posted text when it is newer than the last written.
    // Caller holds g_hb_io.
    void hb_flush()
    {
        AcquireSRWLockExclusive(&g_hb_lock);
        const uint64_t seq = g_hb_seq;
        const std::string text = seq > g_hb_done ? g_hb_text : std::string();
        ReleaseSRWLockExclusive(&g_hb_lock);
        if (seq <= g_hb_done) return;
        write_atomic(g_out, g_tmp, text);
        g_hb_done = seq;
    }

    DWORD WINAPI hb_thread(void *arg)
    {
        const HMODULE self = static_cast<HMODULE>(arg);
        for (;;)
        {
            WaitForSingleObject(g_hb_event, INFINITE);
            AcquireSRWLockExclusive(&g_hb_io);
            const bool stop = g_hb_stop != 0;
            if (!stop) hb_flush();
            ReleaseSRWLockExclusive(&g_hb_io);
            if (stop) break;
        }
        InterlockedExchange(&g_hb_alive, 0);
        FreeLibraryAndExitThread(self, 0);   // the DLL may be unloaded meanwhile
    }

    // AddonInit: start the writer, or keep the one a previous load left
    // running. Without one, write_heartbeat writes in place as before.
    void hb_start()
    {
        InterlockedExchange(&g_hb_stop, 0);
        if (g_hb_event == nullptr) g_hb_event = CreateEventW(nullptr, FALSE, FALSE, nullptr);
        if (g_hb_event == nullptr || InterlockedCompareExchange(&g_hb_alive, 1, 0) != 0) return;
        HMODULE self = nullptr;
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, reinterpret_cast<LPCWSTR>(&hb_thread), &self);
        HANDLE t = self ? CreateThread(nullptr, 0, hb_thread, self, 0, nullptr) : nullptr;
        if (t) { CloseHandle(t); return; }
        if (self) FreeLibrary(self);
        InterlockedExchange(&g_hb_alive, 0);
    }

    // Caller holds g_lock. Hands the text to the writer thread.
    void hb_post(std::string &&text)
    {
        AcquireSRWLockExclusive(&g_hb_lock);
        g_hb_text = std::move(text);
        ++g_hb_seq;
        ReleaseSRWLockExclusive(&g_hb_lock);
        if (g_hb_alive != 0 && g_hb_stop == 0) { SetEvent(g_hb_event); return; }
        // No writer: in place. A writer that was killed while it held g_hb_io
        // (process exit) never lets go, so this waits a little at most.
        for (int i = 0; i < 250; ++i)
        {
            if (TryAcquireSRWLockExclusive(&g_hb_io))
            {
                hb_flush();
                ReleaseSRWLockExclusive(&g_hb_io);
                return;
            }
            Sleep(1);
        }
    }

    // The add-on's work area in percent, as core/autotune.ran_at_exact
    // reads it: dlss5-feed.cfg work_resolution=NN, else OptiScaler.ini
    // WorkingScale=0.NN. Read once at load, like the add-ons read their own
    // config; -1 when no file has the key (the bench file then leaves
    // work_area out). Both add-ons format with the machine's locale, so
    // "0,75" is a decimal; "1.2.3" or "auto" is no number.
    int g_work_area = -1;

    bool cfg_number(const wchar_t *path, const char *key, double &out)
    {
        HANDLE h = CreateFileW(path, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_WRITE | FILE_SHARE_DELETE,
            nullptr, OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (h == INVALID_HANDLE_VALUE) return false;
        std::string t(65536, '\0');
        DWORD n = 0;
        const BOOL ok = ReadFile(h, &t[0], static_cast<DWORD>(t.size()), &n, nullptr);
        CloseHandle(h);
        if (!ok) return false;
        t.resize(n);
        const size_t klen = strlen(key);
        size_t at = 0;
        while (at < t.size())
        {
            size_t end = t.find('\n', at);
            if (end == std::string::npos) end = t.size();
            size_t i = at;
            while (i < end && (t[i] == ' ' || t[i] == '\t')) ++i;
            if (end - i > klen && _strnicmp(&t[i], key, klen) == 0)
            {
                i += klen;
                while (i < end && (t[i] == ' ' || t[i] == '\t')) ++i;
                if (i < end && t[i] == '=')
                {
                    ++i;
                    while (i < end && (t[i] == ' ' || t[i] == '\t')) ++i;
                    std::string v;
                    while (i < end && ((t[i] >= '0' && t[i] <= '9') || t[i] == '.' || t[i] == ','))
                        v += t[i] == ',' ? '.' : t[i], ++i;
                    if (v.empty() || std::count(v.begin(), v.end(), '.') > 1 || v == ".") return false;
                    out = strtod(v.c_str(), nullptr);
                    return true;
                }
            }
            at = end + 1;
        }
        return false;
    }

    void read_work_area(const wchar_t *dir)
    {
        if (dir[0] == L'\0') return;
        wchar_t p[MAX_PATH * 2];
        double v = 0;
        bool got = false;
        wcscpy_s(p, dir); wcscat_s(p, L"dlss5-feed.cfg");
        if (cfg_number(p, "work_resolution", v)) got = true;
        else
        {
            wcscpy_s(p, dir); wcscat_s(p, L"OptiScaler.ini");
            if (cfg_number(p, "WorkingScale", v)) { v *= 100.0; got = true; }
        }
        if (!got || !(v == v)) return;
        v = nearbyint(v);
        g_work_area = static_cast<int>(v < 25.0 ? 25.0 : v > 100.0 ? 100.0 : v);
    }

    unsigned long long unix_now()
    {
        FILETIME ft; GetSystemTimeAsFileTime(&ft);
        return ((static_cast<unsigned long long>(ft.dwHighDateTime) << 32 | ft.dwLowDateTime) - 116444736000000000ULL) / 10000000ULL;
    }

    // ---- video memory ----

    // Test seam: a host exporting DLSS5ProbeTestVram answers first. ReShade
    // exports no such function.
    using test_vram_fn = bool(*)(uint64_t *used, uint64_t *budget);

    // Caller holds g_lock. Once a second from the heartbeat tick. DXGI's
    // per-process numbers come from WDDM, so they also cover a Vulkan game
    // (the same figures VK_EXT_memory_budget reports on Windows) and need no
    // Vulkan entry point. dxgi.dll is loaded from the system folder so a
    // ReShade dxgi.dll proxy in the game folder is not the one asked.
    void vram_update()
    {
        static const auto test = reinterpret_cast<test_vram_fn>(
            GetProcAddress(reshade::internal::get_reshade_module_handle(), "DLSS5ProbeTestVram"));
        uint64_t used = 0, budget = 0;
        if (test != nullptr && test(&used, &budget) && budget != 0)
        {
            g_vram_known = true; g_vram_used = used; g_vram_budget = budget;
            return;
        }
        g_vram_known = false;
        if (!g_luid_known) return;
        const bool same = g_adapter_luid.LowPart == g_luid.LowPart && g_adapter_luid.HighPart == g_luid.HighPart;
        if (!same || (g_adapter == nullptr && !g_adapter_tried))
        {
            // The old adapter object is kept, not released: Release at
            // process exit can run after dxgi.dll is gone. One per LUID.
            g_adapter = nullptr;
            g_adapter_luid = g_luid;
            g_adapter_tried = true;
            wchar_t sys[MAX_PATH] = {};
            const UINT n = GetSystemDirectoryW(sys, MAX_PATH - 16);
            if (n == 0 || n >= MAX_PATH - 16) return;
            wcscat_s(sys, L"\\dxgi.dll");
            static HMODULE dxgi = nullptr;
            if (dxgi == nullptr) dxgi = LoadLibraryW(sys);   // kept loaded
            using create_fn = HRESULT(WINAPI *)(REFIID, void **);
            const auto create = dxgi ? reinterpret_cast<create_fn>(GetProcAddress(dxgi, "CreateDXGIFactory1")) : nullptr;
            IDXGIFactory4 *f = nullptr;
            if (create == nullptr || FAILED(create(__uuidof(IDXGIFactory4), reinterpret_cast<void **>(&f))) || f == nullptr) return;
            IDXGIAdapter3 *a = nullptr;
            if (SUCCEEDED(f->EnumAdapterByLuid(g_luid, __uuidof(IDXGIAdapter3), reinterpret_cast<void **>(&a))))
                g_adapter = a;
            f->Release();
        }
        if (g_adapter == nullptr) return;
        DXGI_QUERY_VIDEO_MEMORY_INFO info = {};
        if (FAILED(g_adapter->QueryVideoMemoryInfo(0, DXGI_MEMORY_SEGMENT_GROUP_LOCAL, &info)) || info.Budget == 0) return;
        g_vram_known = true; g_vram_used = info.CurrentUsage; g_vram_budget = info.Budget;
    }

    // Caller holds g_lock (exclusive). Runtime calls happen on the render thread.
    void collect_techniques(effect_runtime *rt)
    {
        g_enabled.clear();
        g_techniques_total = 0;
        g_techniques_known = false;
        if (rt == nullptr) return;
        rt->enumerate_techniques(nullptr, [](effect_runtime *r, effect_technique t, void *) {
            ++g_techniques_total;
            if (!r->get_technique_state(t)) return;
            char tech[256] = {}, eff[256] = {};
            size_t tn = sizeof(tech), en = sizeof(eff);
            r->get_technique_name(t, tech, &tn);
            r->get_technique_effect_name(t, eff, &en);
            std::string s(eff);
            s += ':';
            s += tech;
            if (g_enabled.size() < 64) g_enabled.push_back(std::move(s));
        }, nullptr);
        g_techniques_known = true;
    }

    // Caller holds g_lock. Builds the text; the writer thread puts it on
    // disk (temp file, then MoveFileExW REPLACE).
    void write_heartbeat(const char *reason)
    {
        if (g_out[0] == L'\0') return;
        std::string o;
        o.reserve(2048);
        char b[256];
        o += "{\n  \"probe\": \"dlss5-probe\",\n  \"probe_version\": \"" PROBE_VERSION "\",\n";
        snprintf(b, sizeof(b), "  \"reshade_api_version\": %d,\n  \"pid\": %lu,\n", RESHADE_API_VERSION, GetCurrentProcessId());
        o += b;
        o += "  \"exe\": "; json_str(o, g_exe_utf8); o += ",\n";
        o += "  \"reason\": \""; o += reason; o += "\",\n";
        o += "  \"api\": \""; o += g_api; o += "\",\n";
        snprintf(b, sizeof(b), "  \"back_buffer\": {\"width\": %u, \"height\": %u, \"format\": %u, \"format_name\": ", g_bb_w, g_bb_h, g_bb_fmt);
        o += b;
        const char *fn = format_name(g_bb_fmt);
        if (fn) { o += '"'; o += fn; o += '"'; } else o += "null";
        o += "},\n";
        snprintf(b, sizeof(b),
            "  \"swapchains_inited\": %llu,\n  \"presents\": %llu,\n  \"reshade_presents\": %llu,\n"
            "  \"effect_runtimes\": %ld,\n  \"effect_runtimes_total\": %llu,\n  \"effect_frames\": %llu,\n"
            "  \"frame_ms_last\": %.3f,\n  \"frame_ms_avg\": %.3f,\n",
            g_swapchains_inited, g_presents, g_reshade_presents, g_runtimes, g_runtimes_total, g_effect_frames,
            g_last_ms, g_avg_ms);
        o += b;
        LARGE_INTEGER now; QueryPerformanceCounter(&now);
        const stats_t st = stats(now.QuadPart);
        snprintf(b, sizeof(b),
            "  \"frames_last_120\": %u,\n  \"effect_frames_last_120\": %u,\n  \"frame_ms_avg_2s\": %.3f,\n  \"effects_cost_ms\": ",
            st.n120, st.fx120, st.avg2s);
        o += b;
        if (st.cost_known) { snprintf(b, sizeof(b), "%.3f,\n", st.cost); o += b; } else o += "null,\n";
        if (g_vram_known)
        {
            snprintf(b, sizeof(b), "  \"vram_used_mb\": %llu,\n  \"vram_budget_mb\": %llu,\n",
                g_vram_used / 1048576ULL, g_vram_budget / 1048576ULL);
            o += b;
        }
        o += "  \"bench_state\": \""; o += bench_state_name(); o += "\",\n";
        o += "  \"bench_msg\": "; json_str(o, g_bench == BENCH_FAILED ? g_bench_msg : std::string()); o += ",\n";
        if (!g_verdict.empty())
        {
            o += "  \"user_verdict\": \""; o += g_verdict; o += "\",\n";
            o += "  \"user_verdict_utc\": \""; o += g_verdict_utc; o += "\",\n";
            o += "  \"user_note\": "; json_str(o, g_note); o += ",\n";
        }
        if (g_techniques_known)
        {
            snprintf(b, sizeof(b), "  \"techniques_total\": %u,\n  \"techniques_enabled\": [", g_techniques_total);
            o += b;
            for (size_t i = 0; i < g_enabled.size(); ++i)
            {
                if (i) o += ", ";
                json_str(o, g_enabled[i]);
            }
            o += "],\n";
        }
        o += "  \"started_utc\": \""; o += g_started_utc; o += "\",\n";
        o += "  \"written_utc\": \""; o += utc_now(); o += "\",\n";
        o += "  \"last_present_utc\": ";
        if (g_last_present_utc.empty()) o += "null"; else { o += '"'; o += g_last_present_utc; o += '"'; }
        o += "\n}\n";
        hb_post(std::move(o));
    }

    void maybe_write(LONGLONG now)
    {
        if (now - g_last_write_qpc < g_freq.QuadPart) return;
        g_last_write_qpc = now;
        if (g_window_frames) g_avg_ms = g_window_ms_sum / static_cast<double>(g_window_frames);
        g_window_ms_sum = 0.0; g_window_frames = 0;
        collect_techniques(g_runtime);
        vram_update();
        write_heartbeat("tick");
    }

    // ---- on/off screenshot ----

    // Back buffer formats ReShade hands back at 4 bytes per pixel, read as
    // RGBA8. 0 = no init_swapchain seen yet.
    bool shot_format_ok(uint32_t f)
    {
        switch (f) { case 0: case 24: case 28: case 29: case 87: case 88: case 91: case 93: return true; }
        return false;
    }

    // 5x7 glyphs for the two labels, rows top to bottom, bit 4 = left column.
    const uint8_t *glyph(char c)
    {
        static const uint8_t o[7] = { 0x00, 0x00, 0x0E, 0x11, 0x11, 0x11, 0x0E };
        static const uint8_t n[7] = { 0x00, 0x00, 0x1E, 0x11, 0x11, 0x11, 0x11 };
        static const uint8_t f[7] = { 0x06, 0x08, 0x1E, 0x08, 0x08, 0x08, 0x08 };
        return c == 'o' ? o : c == 'n' ? n : f;
    }

    // White text on a black box at (x0, y0) of an RGB image, s pixels per font pixel.
    void label(uint8_t *rgb, uint32_t W, uint32_t H, uint32_t x0, uint32_t y0, const char *t, uint32_t s)
    {
        const uint32_t len = static_cast<uint32_t>(strlen(t));
        const uint32_t bw = (len * 6 + 1) * s, bh = 9 * s;
        for (uint32_t y = 0; y < bh && y0 + y < H; ++y)
            for (uint32_t x = 0; x < bw && x0 + x < W; ++x)
            {
                const uint32_t gx = x / s, gy = y / s;   // font cells, one cell of border
                bool ink = false;
                if (gy >= 1 && gy <= 7 && gx >= 1)
                {
                    const uint32_t i = (gx - 1) / 6, cx = (gx - 1) % 6;
                    if (i < len && cx < 5) ink = ((glyph(t[i])[gy - 1] >> (4 - cx)) & 1) != 0;
                }
                uint8_t *p = rgb + (static_cast<size_t>(y0 + y) * W + x0 + x) * 3;
                p[0] = p[1] = p[2] = ink ? 255 : 0;
            }
    }

    struct shot_job
    {
        std::vector<uint8_t> on, off;   // RGBA8, w x h each
        uint32_t w, h;
        std::wstring dir, stem;
        HMODULE self;                   // our own reference while the thread runs
    };

    void png_sink(void *ctx, void *data, int size)
    {
        auto *v = static_cast<std::vector<uint8_t> *>(ctx);
        v->insert(v->end(), static_cast<uint8_t *>(data), static_cast<uint8_t *>(data) + size);
    }

    // Writes bytes to dir\stem.png (stem-2 .. stem-9 when taken) through a
    // temp file. The final path, or "" on failure.
    std::wstring write_new(const std::wstring &dir, const std::wstring &stem, const std::vector<uint8_t> &bytes)
    {
        const std::wstring tmp = dir + L"\\" + stem + L".png.tmp";
        HANDLE h = CreateFileW(tmp.c_str(), GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (h == INVALID_HANDLE_VALUE) return {};
        DWORD wr = 0;
        const BOOL ok = WriteFile(h, bytes.data(), static_cast<DWORD>(bytes.size()), &wr, nullptr) && wr == bytes.size();
        CloseHandle(h);
        if (ok)
            for (int i = 1; i <= 9; ++i)
            {
                const std::wstring p = dir + L"\\" + stem + (i > 1 ? L"-" + std::to_wstring(i) : std::wstring()) + L".png";
                if (MoveFileExW(tmp.c_str(), p.c_str(), MOVEFILE_WRITE_THROUGH)) return p;
                const DWORD e = GetLastError();
                if (e != ERROR_ALREADY_EXISTS && e != ERROR_FILE_EXISTS) break;
            }
        DeleteFileW(tmp.c_str());
        return {};
    }

    // Composes on | off (or on over off when wider than 1.6:1), labels both,
    // encodes the PNG and writes it. Runs on the worker thread; deletes j.
    void shot_save(shot_job *j)
    {
        const uint32_t w = j->w, h = j->h;
        const bool side = static_cast<uint64_t>(w) * 10 <= static_cast<uint64_t>(h) * 16;
        const uint32_t W = side ? w * 2 : w, H = side ? h : h * 2;
        std::vector<uint8_t> rgb(static_cast<size_t>(W) * H * 3), png;
        const uint32_t s = (w < h ? w : h) / 150 ? (w < h ? w : h) / 150 : 1;
        for (int k = 0; k < 2; ++k)
        {
            const uint8_t *src = (k ? j->off : j->on).data();
            const uint32_t ox = side && k ? w : 0, oy = !side && k ? h : 0;
            for (uint32_t y = 0; y < h; ++y)
            {
                const uint8_t *a = src + static_cast<size_t>(y) * w * 4;
                uint8_t *d = rgb.data() + (static_cast<size_t>(oy + y) * W + ox) * 3;
                for (uint32_t x = 0; x < w; ++x, a += 4, d += 3) { d[0] = a[0]; d[1] = a[1]; d[2] = a[2]; }
            }
            label(rgb.data(), W, H, ox + 2 * s, oy + 2 * s, k ? "off" : "on", s);
        }
        std::string msg;
        png.reserve(rgb.size() / 2);
        if (!stbi_write_png_to_func(png_sink, &png, static_cast<int>(W), static_cast<int>(H), 3, rgb.data(), static_cast<int>(W * 3)))
            msg = "Screenshot failed: PNG encoding failed";
        else
        {
            CreateDirectoryW(j->dir.substr(0, j->dir.find_last_of(L'\\')).c_str(), nullptr);   // Pictures
            CreateDirectoryW(j->dir.c_str(), nullptr);
            const std::wstring p = write_new(j->dir, j->stem, png);
            msg = p.empty() ? "Screenshot failed: cannot write to " + utf8(j->dir.c_str()) : "Screenshot saved: " + utf8(p.c_str());
        }
        AcquireSRWLockExclusive(&g_lock);
        g_shot_msg = msg;
        g_shot_busy = false;
        ReleaseSRWLockExclusive(&g_lock);
        delete j;
    }

    DWORD WINAPI shot_thread(void *arg)
    {
        const HMODULE self = static_cast<shot_job *>(arg)->self;
        shot_save(static_cast<shot_job *>(arg));
        FreeLibraryAndExitThread(self, 0);   // the DLL may be unloaded while we encode
    }

    void shot_set_msg(const std::string &m)
    {
        AcquireSRWLockExclusive(&g_lock);
        g_shot_msg = m;
        ReleaseSRWLockExclusive(&g_lock);
    }

    // Puts the effects state back to what it was before the click.
    void shot_restore(effect_runtime *rt)
    {
        if (rt != nullptr && rt->get_effects_state() != g_shot_prev)
            rt->set_effects_state(g_shot_prev);
    }

    void shot_fail(effect_runtime *rt, const std::string &why)
    {
        shot_restore(rt);
        g_shot = SHOT_IDLE; g_shot_rt = nullptr;
        std::vector<uint8_t>().swap(g_shot_on);
        std::vector<uint8_t>().swap(g_shot_off);
        shot_set_msg("Screenshot failed: " + why);
    }

    bool shot_grab(effect_runtime *rt, std::vector<uint8_t> &px, std::string &err)
    {
        uint32_t w = 0, h = 0;
        rt->get_screenshot_width_and_height(&w, &h);
        if (w == 0 || h == 0 || w > 16384 || h > 16384) { err = "no back buffer size"; return false; }
        if (g_shot_w != 0 && (w != g_shot_w || h != g_shot_h)) { err = "the window size changed"; return false; }
        AcquireSRWLockShared(&g_lock);
        const bool unknown = g_bb_fmt == 0;
        ReleaseSRWLockShared(&g_lock);
        const size_t n = static_cast<size_t>(w) * h * 4;
        px.assign(unknown ? n * 2 : n, 0);    // unknown format: room for 8 bytes per pixel
        if (!rt->capture_screenshot(px.data())) { err = "ReShade could not read the back buffer"; return false; }
        px.resize(n);
        g_shot_w = w; g_shot_h = h;
        return true;
    }

    // Click: remember the effects state, make sure effects are on, and let
    // shot_step take the two frames.
    void shot_start(effect_runtime *rt)
    {
        AcquireSRWLockShared(&g_lock);
        const bool busy = g_shot_busy;
        const uint32_t fmt = g_bb_fmt;
        ReleaseSRWLockShared(&g_lock);
        if (g_shot != SHOT_IDLE || busy) return;
        if (rt == nullptr) { shot_set_msg("Screenshot failed: no effect runtime yet"); return; }
        if (g_bench_rt != nullptr) { shot_set_msg("Screenshot: wait until the benchmark has finished"); return; }
        if (!shot_format_ok(fmt))
        {
            char b[96];
            const char *fn = format_name(fmt);
            if (fn) snprintf(b, sizeof(b), "Screenshot not supported for a %s back buffer", fn);
            else snprintf(b, sizeof(b), "Screenshot not supported for back buffer format %u", fmt);
            shot_set_msg(b);
            return;
        }
        g_shot_rt = rt; g_shot_prev = rt->get_effects_state();
        g_shot_w = g_shot_h = 0; g_shot_frames = 0;
        g_shot = SHOT_ON;
        shot_set_msg("Screenshot: capturing...");
        if (!g_shot_prev)
        {
            rt->set_effects_state(true);
            if (!rt->get_effects_state()) shot_fail(rt, "another add-on keeps effects off");
        }
    }

    // Called from the overlay callback, once per drawn frame.
    void shot_step(effect_runtime *rt)
    {
        if (g_shot == SHOT_IDLE || rt != g_shot_rt) return;
        AcquireSRWLockShared(&g_lock);
        const bool fx = g_fx_this_frame;
        ReleaseSRWLockShared(&g_lock);
        std::string err;
        if (g_shot == SHOT_ON)
        {
            if (!fx) return;                       // effects have not run in this frame
            if (!shot_grab(rt, g_shot_on, err)) { shot_fail(rt, err); return; }
            rt->set_effects_state(false);
            if (rt->get_effects_state()) { shot_fail(rt, "another add-on keeps effects on"); return; }
            g_shot = SHOT_OFF; g_shot_frames = 0;
            return;
        }
        if (fx) return;                            // effects still ran in this frame
        const bool ok = shot_grab(rt, g_shot_off, err);
        shot_restore(rt);                          // at once, before anything else
        if (!ok) { shot_fail(rt, err); return; }

        wchar_t prof[MAX_PATH] = {};
        const DWORD pn = GetEnvironmentVariableW(L"USERPROFILE", prof, MAX_PATH);
        if (pn == 0 || pn >= MAX_PATH) { shot_fail(rt, "USERPROFILE is not set"); return; }
        const wchar_t *base = wcsrchr(g_exe, L'\\');
        std::wstring stem = base ? base + 1 : L"game";
        const size_t dot = stem.find_last_of(L'.');
        if (dot != std::wstring::npos && dot > 0) stem.resize(dot);
        SYSTEMTIME st; GetSystemTime(&st);
        wchar_t ts[32];
        swprintf_s(ts, L"-%04u%02u%02uT%02u%02u%02uZ", st.wYear, st.wMonth, st.wDay, st.wHour, st.wMinute, st.wSecond);

        auto *j = new shot_job{ std::move(g_shot_on), std::move(g_shot_off), g_shot_w, g_shot_h,
            std::wstring(prof) + L"\\Pictures\\DLSS5-Autopilot", stem + ts, nullptr };
        g_shot_on.clear(); g_shot_off.clear();
        g_shot = SHOT_IDLE; g_shot_rt = nullptr;
        AcquireSRWLockExclusive(&g_lock);
        g_shot_busy = true;
        g_shot_msg = "Screenshot: saving...";
        ReleaseSRWLockExclusive(&g_lock);
        // PNG encoding takes a while at 4K; keep it off the render thread.
        GetModuleHandleExW(GET_MODULE_HANDLE_EX_FLAG_FROM_ADDRESS, reinterpret_cast<LPCWSTR>(&shot_thread), &j->self);
        HANDLE t = j->self ? CreateThread(nullptr, 0, shot_thread, j, 0, nullptr) : nullptr;
        if (t) { CloseHandle(t); return; }
        if (j->self) FreeLibrary(j->self);
        shot_save(j);                              // no thread: do it here
    }

    // Called from reshade_present: give up when the frames never come.
    void shot_tick(effect_runtime *rt)
    {
        if (g_shot == SHOT_IDLE || rt != g_shot_rt) return;
        if (++g_shot_frames < 120) return;
        shot_fail(rt, g_shot == SHOT_ON ? "no frame with effects on in 120 frames"
                                        : "no frame with effects off in 120 frames (keep this tab open)");
    }

    // ---- clip request ----

    // dlss5-clip-request.json next to the exe; the Autopilot window's
    // watcher (core/clip.py take_request) reads and removes it.
    void request_clip()
    {
        FILETIME ft; GetSystemTimeAsFileTime(&ft);
        const unsigned long long unix_s =
            ((static_cast<unsigned long long>(ft.dwHighDateTime) << 32 | ft.dwLowDateTime) - 116444736000000000ULL) / 10000000ULL;
        char b[96];
        const int n = snprintf(b, sizeof(b), "{\"seconds\": 20, \"utc\": %llu}\n", unix_s);
        bool ok = false;
        if (g_clip[0] != L'\0')
        {
            HANDLE h = CreateFileW(g_clip_tmp, GENERIC_WRITE, 0, nullptr, CREATE_ALWAYS, FILE_ATTRIBUTE_NORMAL, nullptr);
            if (h != INVALID_HANDLE_VALUE)
            {
                DWORD wr = 0;
                ok = WriteFile(h, b, static_cast<DWORD>(n), &wr, nullptr) && wr == static_cast<DWORD>(n);
                CloseHandle(h);
                ok = ok && MoveFileExW(g_clip_tmp, g_clip, MOVEFILE_REPLACE_EXISTING | MOVEFILE_WRITE_THROUGH);
                if (!ok) DeleteFileW(g_clip_tmp);
            }
        }
        LARGE_INTEGER now; QueryPerformanceCounter(&now);
        g_clip_qpc = ok ? now.QuadPart : 0;
        g_clip_err = ok ? std::string() : "Clip request failed: cannot write " + utf8(g_clip[0] ? g_clip : L"(no exe folder)");
    }

    // ---- benchmark ----

    bool is_feed(const std::string &entry);

    struct bench_half { uint32_t frames; double avg, p1; };

    // Mean and 1% low (the 99th-percentile frame time) of one half.
    bench_half bench_stats(std::vector<float> v)
    {
        bench_half r = { static_cast<uint32_t>(v.size()), 0.0, 0.0 };
        if (v.empty()) return r;
        std::sort(v.begin(), v.end());
        double sum = 0.0;
        for (float x : v) sum += x;
        r.avg = sum / static_cast<double>(v.size());
        r.p1 = v[(v.size() * 99 + 99) / 100 - 1];   // index ceil(0.99 n) - 1
        return r;
    }

    // Puts the effects state back to what it was before the benchmark.
    void bench_restore(effect_runtime *rt)
    {
        if (rt != nullptr && rt->get_effects_state() != g_bench_prev)
            rt->set_effects_state(g_bench_prev);
    }

    // Caller holds g_lock.
    void bench_set(bench_state_t s, const std::string &msg)
    {
        g_bench = s;
        g_bench_msg = msg;
        if (s != BENCH_ON && s != BENCH_OFF)
        {
            std::vector<float>().swap(g_bench_on);
            std::vector<float>().swap(g_bench_off);
        }
        write_heartbeat("bench");
    }

    void bench_fail(effect_runtime *rt, const std::string &why)
    {
        bench_restore(rt);
        g_bench_rt = nullptr;
        AcquireSRWLockExclusive(&g_lock);
        bench_set(BENCH_FAILED, why);
        ReleaseSRWLockExclusive(&g_lock);
    }

    // Render thread: the overlay button or a request file.
    void bench_start(effect_runtime *rt, uint32_t seconds)
    {
        if (g_bench_rt != nullptr) return;   // one at a time
        if (rt == nullptr) { bench_fail(nullptr, "no effect runtime yet"); return; }
        if (g_shot != SHOT_IDLE) { bench_fail(nullptr, "a screenshot is being taken"); return; }
        g_bench_prev = rt->get_effects_state();
        if (!g_bench_prev)
        {
            rt->set_effects_state(true);
            if (!rt->get_effects_state()) { bench_fail(rt, "another add-on keeps effects off"); return; }
        }
        g_bench_rt = rt;
        LARGE_INTEGER now; QueryPerformanceCounter(&now);
        AcquireSRWLockExclusive(&g_lock);
        g_bench_seconds = seconds;
        g_bench_phase_qpc = now.QuadPart;
        g_bench_on.clear(); g_bench_off.clear();
        g_bench_on_fx = g_bench_off_fx = 0;
        bench_set(BENCH_ON, std::string());
        ReleaseSRWLockExclusive(&g_lock);
    }

    // Caller holds g_lock. dlss5-bench.json, the shape core/benchmark.py reads.
    bool bench_write(const bench_half &on, const bench_half &off, uint32_t w, uint32_t h)
    {
        std::string feeds;
        for (const std::string &t : g_enabled)
            if (is_feed(t)) { if (!feeds.empty()) feeds += ", "; feeds += t; }
        const size_t slash = g_exe_utf8.find_last_of('\\');
        const std::string exe = slash == std::string::npos ? g_exe_utf8 : g_exe_utf8.substr(slash + 1);
        char b[512];
        std::string o;
        snprintf(b, sizeof(b),
            "{\"probe\": \"dlss5-probe\", \"probe_version\": \"" PROBE_VERSION "\", \"utc\": %llu, "
            "\"api\": \"%s\", \"width\": %u, \"height\": %u, \"seconds\": %u, "
            "\"on\": {\"frames\": %u, \"avg_ms\": %.3f, \"p1_low_ms\": %.3f}, "
            "\"off\": {\"frames\": %u, \"avg_ms\": %.3f, \"p1_low_ms\": %.3f}, \"feed_technique\": ",
            unix_now(), g_api, w, h, g_bench_seconds, on.frames, on.avg, on.p1, off.frames, off.avg, off.p1);
        o += b;
        json_str(o, feeds);
        o += ", \"exe\": ";
        json_str(o, exe);
        if (g_work_area >= 0)
        {
            snprintf(b, sizeof(b), ", \"work_area\": %d", g_work_area);
            o += b;
        }
        o += "}\n";
        return write_atomic(g_bench_out, g_bench_tmp, o);
    }

    // Render thread, from reshade_present: switch halves and finish.
    void bench_step(effect_runtime *rt, LONGLONG now)
    {
        if (g_bench_rt == nullptr || rt != g_bench_rt) return;
        AcquireSRWLockShared(&g_lock);
        const bench_state_t s = g_bench;
        const LONGLONG since = now - g_bench_phase_qpc;
        const LONGLONG half = g_freq.QuadPart * g_bench_seconds / 2;
        ReleaseSRWLockShared(&g_lock);
        if (since < half) return;
        if (s == BENCH_ON)
        {
            rt->set_effects_state(false);
            if (rt->get_effects_state()) { bench_fail(rt, "another add-on keeps effects on"); return; }
            AcquireSRWLockExclusive(&g_lock);
            g_bench_phase_qpc = now;
            bench_set(BENCH_OFF, std::string());
            ReleaseSRWLockExclusive(&g_lock);
            return;
        }
        bench_restore(rt);                       // at once, before anything else
        g_bench_rt = nullptr;
        uint32_t w = 0, h = 0;
        rt->get_screenshot_width_and_height(&w, &h);
        AcquireSRWLockExclusive(&g_lock);
        const bench_half on = bench_stats(g_bench_on), off = bench_stats(g_bench_off);
        if (g_bb_w != 0) { w = g_bb_w; h = g_bb_h; }
        char b[192];
        if (on.frames < 10 || off.frames < 10)
        {
            snprintf(b, sizeof(b), "too few frames (%u with effects, %u without)", on.frames, off.frames);
            bench_set(BENCH_FAILED, b);
        }
        else if (g_bench_on_fx * 2 < on.frames)
            bench_set(BENCH_FAILED, "effects did not run in the effects-on half - is a technique enabled?");
        else if (g_bench_off_fx * 2 > off.frames)
            bench_set(BENCH_FAILED, "effects kept running in the effects-off half");
        else if (!bench_write(on, off, w, h))
            bench_set(BENCH_FAILED, "cannot write " + utf8(g_bench_out[0] ? g_bench_out : L"(no exe folder)"));
        else
        {
            snprintf(b, sizeof(b), "Benchmark: effects on %.1f ms avg (1%% low %.1f), off %.1f ms avg (1%% low %.1f)",
                on.avg, on.p1, off.avg, off.p1);
            bench_set(BENCH_DONE, b);
        }
        ReleaseSRWLockExclusive(&g_lock);
    }

    // The number after "key": in a small JSON object, or false. A fraction
    // is dropped; a sign or an exponent makes it unusable.
    bool json_uint(const char *s, const char *key, unsigned long long &out)
    {
        const char *p = strstr(s, key);
        if (p == nullptr) return false;
        p += strlen(key);
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') ++p;
        if (*p++ != ':') return false;
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') ++p;
        if (*p < '0' || *p > '9') return false;
        unsigned long long v = 0;
        for (; *p >= '0' && *p <= '9'; ++p)
        {
            if (v > 100000000000ULL) return false;
            v = v * 10 + static_cast<unsigned long long>(*p - '0');
        }
        if (*p == '.') { ++p; while (*p >= '0' && *p <= '9') ++p; }
        if (*p == 'e' || *p == 'E') return false;
        out = v;
        return true;
    }

    // dlss5-bench-request.json next to the exe, written by the Autopilot
    // window: {"seconds": 60, "utc": <unix>}. Looked for at most once a
    // second, read, then deleted whatever it held. The clip request's rules:
    // utc from 120 s ago to 5 s ahead, or it is a leftover and ignored.
    void bench_poll(effect_runtime *rt, LONGLONG now)
    {
        if (g_bench_req[0] == L'\0' || now - g_bench_poll_qpc < g_freq.QuadPart) return;
        g_bench_poll_qpc = now;
        if (GetFileAttributesW(g_bench_req) == INVALID_FILE_ATTRIBUTES) return;
        HANDLE f = CreateFileW(g_bench_req, GENERIC_READ, FILE_SHARE_READ | FILE_SHARE_DELETE, nullptr,
            OPEN_EXISTING, FILE_ATTRIBUTE_NORMAL, nullptr);
        if (f == INVALID_HANDLE_VALUE) return;   // being written: next second
        char b[513] = {};
        DWORD n = 0;
        const BOOL read = ReadFile(f, b, sizeof(b) - 1, &n, nullptr);
        CloseHandle(f);
        DeleteFileW(g_bench_req);
        if (!read) return;
        b[n] = '\0';
        const char *p = b;
        if (static_cast<unsigned char>(p[0]) == 0xEF && static_cast<unsigned char>(p[1]) == 0xBB && static_cast<unsigned char>(p[2]) == 0xBF) p += 3;
        while (*p == ' ' || *p == '\t' || *p == '\r' || *p == '\n') ++p;
        unsigned long long utc = 0, secs = 60;
        if (*p != '{' || !json_uint(p, "\"utc\"", utc)) return;
        const unsigned long long t = unix_now();
        if (utc + 120 < t || utc > t + 5) return;   // stale or from the future
        if (g_bench_rt != nullptr) return;       // one is running already
        if (strstr(p, "\"seconds\"") != nullptr && !json_uint(p, "\"seconds\"", secs))
        {
            bench_fail(nullptr, "the request's seconds is not a number");
            return;
        }
        if (secs < 10 || secs > 300)
        {
            char m[96];
            snprintf(m, sizeof(m), "the request asks for %llu s; 10 to 300 s are allowed", secs);
            bench_fail(nullptr, m);
            return;
        }
        bench_start(rt, static_cast<uint32_t>(secs));
    }

    // ---- events ----

    void on_init_swapchain(swapchain *sc, bool /*resize*/)
    {
        device *dev = sc->get_device();
        resource_desc d = dev->get_resource_desc(sc->get_current_back_buffer());
        LUID luid = {};
        const bool luid_ok = dev->get_property(device_properties::adapter_luid, &luid)
            && (luid.LowPart != 0 || luid.HighPart != 0);
        AcquireSRWLockExclusive(&g_lock);
        ++g_swapchains_inited;
        if (luid_ok) { g_luid = luid; g_luid_known = true; }
        g_api = api_name(dev->get_api());
        g_bb_w = d.texture.width; g_bb_h = d.texture.height; g_bb_fmt = static_cast<uint32_t>(d.texture.format);
        ReleaseSRWLockExclusive(&g_lock);
    }

    void on_present(command_queue *, swapchain *, const rect *, const rect *, uint32_t, const rect *)
    {
        LARGE_INTEGER now; QueryPerformanceCounter(&now);
        AcquireSRWLockExclusive(&g_lock);
        ++g_presents;
        if (g_last_present_qpc)
        {
            g_last_ms = 1000.0 * static_cast<double>(now.QuadPart - g_last_present_qpc) / static_cast<double>(g_freq.QuadPart);
            g_window_ms_sum += g_last_ms; ++g_window_frames;
            g_ring[g_ring_n++ % RING] = { now.QuadPart, static_cast<float>(g_last_ms), g_fx_prev_frame };
            // Benchmark samples, the first 2 s after each switch skipped.
            if ((g_bench == BENCH_ON || g_bench == BENCH_OFF) && now.QuadPart - g_bench_phase_qpc >= 2 * g_freq.QuadPart)
            {
                std::vector<float> &v = g_bench == BENCH_ON ? g_bench_on : g_bench_off;
                if (v.size() < 2000000)
                {
                    v.push_back(static_cast<float>(g_last_ms));
                    if (g_fx_prev_frame) ++(g_bench == BENCH_ON ? g_bench_on_fx : g_bench_off_fx);
                }
            }
        }
        g_fx_prev_frame = false;
        g_last_present_qpc = now.QuadPart;
        ReleaseSRWLockExclusive(&g_lock);
    }

    void on_reshade_present(effect_runtime *rt)
    {
        LARGE_INTEGER now; QueryPerformanceCounter(&now);
        AcquireSRWLockExclusive(&g_lock);
        ++g_reshade_presents;
        g_fx_prev_frame = g_fx_this_frame;
        g_fx_this_frame = false;
        g_runtime = rt;
        g_last_present_utc = utc_now();
        maybe_write(now.QuadPart);
        ReleaseSRWLockExclusive(&g_lock);
        shot_tick(rt);
        bench_step(rt, now.QuadPart);
        bench_poll(rt, now.QuadPart);
    }

    void on_begin_effects(effect_runtime *, command_list *, resource_view, resource_view)
    {
        AcquireSRWLockExclusive(&g_lock);
        g_in_effects = true;
        ReleaseSRWLockExclusive(&g_lock);
    }

    void on_finish_effects(effect_runtime *, command_list *, resource_view, resource_view)
    {
        AcquireSRWLockExclusive(&g_lock);
        if (g_in_effects) { ++g_effect_frames; g_fx_this_frame = true; }
        g_in_effects = false;
        ReleaseSRWLockExclusive(&g_lock);
    }

    void on_init_effect_runtime(effect_runtime *rt)
    {
        AcquireSRWLockExclusive(&g_lock);
        ++g_runtimes; ++g_runtimes_total;
        g_runtime = rt;
        write_heartbeat("init_effect_runtime");
        ReleaseSRWLockExclusive(&g_lock);
    }

    void on_destroy_effect_runtime(effect_runtime *rt)
    {
        // The runtime is still valid inside this event: put effects back.
        const bool bench = rt != nullptr && g_bench_rt == rt;
        if (bench) { bench_restore(rt); g_bench_rt = nullptr; }
        AcquireSRWLockExclusive(&g_lock);
        if (bench)
        {
            g_bench = BENCH_FAILED;
            g_bench_msg = "the effect runtime went away";
            std::vector<float>().swap(g_bench_on);
            std::vector<float>().swap(g_bench_off);
        }
        if (g_runtimes > 0) --g_runtimes;
        if (g_runtime == rt)
            g_runtime = nullptr;      // keep the last collected technique list
        if (g_shot != SHOT_IDLE && g_shot_rt == rt)
        {
            g_shot = SHOT_IDLE; g_shot_rt = nullptr;   // nothing left to restore
            g_shot_on.clear(); g_shot_off.clear();
            g_shot_msg = "Screenshot failed: the effect runtime went away";
        }
        write_heartbeat("destroy_effect_runtime");
        ReleaseSRWLockExclusive(&g_lock);
    }

    // ---- overlay ----

    // Virtual-key names without USER32 (GetKeyNameText would add an import).
    std::string key_name(int vk)
    {
        char b[24];
        if ((vk >= 'A' && vk <= 'Z') || (vk >= '0' && vk <= '9')) { b[0] = static_cast<char>(vk); b[1] = 0; return b; }
        if (vk >= 0x70 && vk <= 0x87) { snprintf(b, sizeof(b), "F%d", vk - 0x6F); return b; }
        if (vk >= 0x60 && vk <= 0x69) { snprintf(b, sizeof(b), "Numpad %d", vk - 0x60); return b; }
        switch (vk)
        {
        case 0x91: return "Scroll Lock";
        case 0x13: return "Pause";
        case 0x2D: return "Insert";
        case 0x2E: return "Delete";
        case 0x24: return "Home";
        case 0x23: return "End";
        case 0x21: return "Page Up";
        case 0x22: return "Page Down";
        case 0x90: return "Num Lock";
        case 0xC0: return "`";
        }
        snprintf(b, sizeof(b), "key %d", vk);
        return b;
    }

    // ReShade's effect toggle key ([INPUT] KeyEffects = vk,ctrl,shift,alt), or "".
    std::string effects_key(effect_runtime *rt)
    {
        using get_fn = bool(*)(void *, effect_runtime *, const char *, const char *, char *, size_t *);
        static const auto get = reinterpret_cast<get_fn>(
            GetProcAddress(reshade::internal::get_reshade_module_handle(), "ReShadeGetConfigValue"));
        if (get == nullptr) return {};
        char v[64] = {}; size_t n = sizeof(v) - 1;
        if (!get(reshade::internal::get_current_module_handle(), rt, "INPUT", "KeyEffects", v, &n)) return {};
        if (n > sizeof(v) - 1) n = sizeof(v) - 1;
        int k[4] = {}; int idx = 0; bool any = false;
        for (size_t i = 0; i < n && idx < 4; ++i)   // separators: ',' or '\0'
        {
            if (v[i] >= '0' && v[i] <= '9') { if (k[idx] < 100000) k[idx] = k[idx] * 10 + (v[i] - '0'); any = true; }
            else if (any) { ++idx; any = false; }
        }
        if (k[0] <= 0 || k[0] > 0xFE) return {};
        std::string s;
        if (k[1]) s += "Ctrl+";
        if (k[2]) s += "Shift+";
        if (k[3]) s += "Alt+";
        return s + key_name(k[0]);
    }

    // Effect files a route enables in ReShade's technique list. The standalone
    // and Uplift add-ons may run theirs without it showing here.
    bool is_feed(const std::string &entry)   // "effect.fx:technique"
    {
        static const char *const files[] = { "dlss5_feed.fx:", "dlss5_aio_feed.fx:", "uplift.fx:" };
        for (const char *f : files)
            if (_strnicmp(entry.c_str(), f, strlen(f)) == 0) return true;
        return false;
    }

    void line(const char *fmt, ...)
    {
        char b[512];
        va_list a; va_start(a, fmt); vsnprintf(b, sizeof(b), fmt, a); va_end(a);
        ImGui::TextUnformatted(b);
    }

    // Overlay buttons run on the render thread inside ReShade's Present.
    void save_verdict(const char *v)
    {
        AcquireSRWLockExclusive(&g_lock);
        if (v) { g_verdict = v; g_verdict_utc = utc_now(); }
        g_note = g_note_buf;
        write_heartbeat("user_verdict");
        ReleaseSRWLockExclusive(&g_lock);
    }

    void on_overlay(effect_runtime *rt)
    {
        LARGE_INTEGER now; QueryPerformanceCounter(&now);
        AcquireSRWLockExclusive(&g_lock);
        const stats_t st = stats(now.QuadPart);
        const std::string api = g_api;
        const uint32_t w = g_bb_w, h = g_bb_h, fmt = g_bb_fmt;
        const uint64_t presents = g_presents;
        std::string feeds;
        for (const std::string &t : g_enabled)
            if (is_feed(t)) { if (!feeds.empty()) feeds += ", "; feeds += t; }
        const bool known = g_techniques_known;
        const bool vram = g_vram_known;
        const double vram_used = static_cast<double>(g_vram_used), vram_budget = static_cast<double>(g_vram_budget);
        ReleaseSRWLockExclusive(&g_lock);

        const std::string key = effects_key(rt);
        const char *fn = format_name(fmt);
        if (w != 0)
            line("API: %s, back buffer %ux%u%s%s", api.c_str(), w, h, fn ? " " : "", fn ? fn : "");
        else
            line("API: %s, no swap chain seen yet", api.c_str());
        line("Frames presented: %llu", presents);
        if (rt != nullptr)
            line("Effects: %s, ran on %u of the last %u frames", rt->get_effects_state() ? "on" : "off", st.fx120, st.n120);
        else
            line("Effects ran on %u of the last %u frames", st.fx120, st.n120);
        line("DLSS 5 feed technique: %s", !known ? "not read yet" : feeds.empty() ? "none enabled" : feeds.c_str());
        line("Frame time: %.1f ms avg over the last 2 s", st.avg2s);
        if (st.cost_known)
            line("Effects cost: %.1f ms per frame (%u frames with, %u without)", st.cost, st.on_n, st.off_n);
        else if (!key.empty())
            line("Effects cost: press %s for a few seconds to measure", key.c_str());
        if (vram)
        {
            line("VRAM: %.1f of %.1f GB budget", vram_used / 1073741824.0, vram_budget / 1073741824.0);
            if (vram_used > 0.9 * vram_budget)
                ImGui::TextUnformatted("Near the VRAM limit - a lower work area or another route may help");
        }

        ImGui::Spacing();
        ImGui::TextUnformatted("Did DLSS 5 work in this game?");
        if (ImGui::Button("works")) save_verdict("works");
        ImGui::SameLine();
        if (ImGui::Button("does not work")) save_verdict("not_working");
        if (ImGui::InputText("note (optional)", g_note_buf, sizeof(g_note_buf)))
        {
            AcquireSRWLockShared(&g_lock);
            const bool answered = !g_verdict.empty();
            ReleaseSRWLockShared(&g_lock);
            if (answered) save_verdict(nullptr);   // keep the saved note in step
        }
        AcquireSRWLockShared(&g_lock);
        const std::string verdict = g_verdict, verdict_utc = g_verdict_utc;
        ReleaseSRWLockShared(&g_lock);
        if (!verdict.empty())
            line("Saved: %s at %s", verdict == "works" ? "works" : "does not work", verdict_utc.c_str());

        ImGui::Spacing();
        if (ImGui::Button("on/off screenshot")) shot_start(rt);
        ImGui::SameLine();
        if (ImGui::Button("record 20 s clip")) request_clip();
        // The benchmark switches ReShade's effects off and on: it measures
        // DLSS 5 only where the feed is one of those effects. Off the feed
        // routes it would time whatever else is enabled, so no button.
        if (!feeds.empty())
        {
            ImGui::SameLine();
            if (ImGui::Button("benchmark 60 s")) bench_start(rt, 60);
        }
        shot_step(rt);
        AcquireSRWLockShared(&g_lock);
        const std::string shot_msg = g_shot_msg;
        ReleaseSRWLockShared(&g_lock);
        if (!shot_msg.empty()) ImGui::TextUnformatted(shot_msg.c_str());   // paths may hold '%'
        if (!g_clip_err.empty())
            ImGui::TextUnformatted(g_clip_err.c_str());
        else if (g_clip_qpc != 0)
        {
            const bool unclaimed = now.QuadPart - g_clip_qpc > 5 * g_freq.QuadPart
                && GetFileAttributesW(g_clip) != INVALID_FILE_ATTRIBUTES;
            ImGui::TextUnformatted(unclaimed ? "Autopilot is not running - start it to record"
                                             : "Clip requested - the Autopilot window records it");
        }
        AcquireSRWLockShared(&g_lock);
        const bench_state_t bs = g_bench;
        const std::string bmsg = g_bench_msg;
        const LONGLONG half = g_freq.QuadPart * g_bench_seconds / 2;
        const LONGLONG left = (bs == BENCH_ON ? half : 0) + half - (now.QuadPart - g_bench_phase_qpc);
        ReleaseSRWLockShared(&g_lock);
        if (bs == BENCH_ON || bs == BENCH_OFF)
            line("Benchmark: effects %s, %lld s left", bs == BENCH_ON ? "on" : "off",
                left > 0 ? static_cast<long long>((left + g_freq.QuadPart - 1) / g_freq.QuadPart) : 0LL);
        else if (bs == BENCH_DONE)
            ImGui::TextUnformatted(bmsg.c_str());
        else if (bs == BENCH_FAILED)
            line("Benchmark failed: %s", bmsg.c_str());
    }

    void setup_paths()
    {
        DWORD n = GetModuleFileNameW(nullptr, g_exe, MAX_PATH * 2);
        if (n == 0 || n >= MAX_PATH * 2) { g_exe[0] = L'\0'; return; }
        g_exe_utf8 = utf8(g_exe);
        wcscpy_s(g_out, g_exe);
        wchar_t *slash = wcsrchr(g_out, L'\\');
        if (!slash) { g_out[0] = L'\0'; return; }
        slash[1] = L'\0';
        wcscpy_s(g_tmp, g_out);
        wcscpy_s(g_clip, g_out);
        wcscpy_s(g_clip_tmp, g_out);
        wcscpy_s(g_bench_req, g_out);
        wcscpy_s(g_bench_out, g_out);
        wcscpy_s(g_bench_tmp, g_out);
        wcscat_s(g_bench_req, L"dlss5-bench-request.json");
        read_work_area(g_out);
        wcscat_s(g_bench_out, L"dlss5-bench.json");
        wcscat_s(g_bench_tmp, L"dlss5-bench.json.tmp");
        wcscat_s(g_out, L"dlss5-probe.json");
        wcscat_s(g_tmp, L"dlss5-probe.json.tmp");
        wcscat_s(g_clip, L"dlss5-clip-request.json");
        wcscat_s(g_clip_tmp, L"dlss5-clip-request.json.tmp");
    }
}

extern "C" __declspec(dllexport) bool AddonInit(HMODULE addon_module, HMODULE reshade_module)
{
    if (!reshade::register_addon(addon_module, reshade_module))
        return false;
    g_registered = true;
    QueryPerformanceFrequency(&g_freq);
    setup_paths();
    g_started_utc = utc_now();

    reshade::register_event<reshade::addon_event::init_swapchain>(on_init_swapchain);
    reshade::register_event<reshade::addon_event::present>(on_present);
    reshade::register_event<reshade::addon_event::reshade_present>(on_reshade_present);
    reshade::register_event<reshade::addon_event::reshade_begin_effects>(on_begin_effects);
    reshade::register_event<reshade::addon_event::reshade_finish_effects>(on_finish_effects);
    reshade::register_event<reshade::addon_event::init_effect_runtime>(on_init_effect_runtime);
    reshade::register_event<reshade::addon_event::destroy_effect_runtime>(on_destroy_effect_runtime);
    reshade::register_overlay("DLSS 5 Autopilot", on_overlay);

    hb_start();
    AcquireSRWLockExclusive(&g_lock);
    write_heartbeat("init");
    ReleaseSRWLockExclusive(&g_lock);
    return true;
}

extern "C" __declspec(dllexport) void AddonUninit(HMODULE addon_module, HMODULE reshade_module)
{
    if (!g_registered) return;
    // A benchmark still running: its runtime was not destroyed (that event
    // clears g_bench_rt), so it is alive and gets its effects state back.
    const bool bench = g_bench_rt != nullptr;
    if (bench) { bench_restore(g_bench_rt); g_bench_rt = nullptr; }
    AcquireSRWLockExclusive(&g_lock);
    if (bench) { g_bench = BENCH_FAILED; g_bench_msg = "the add-on was unloaded"; }
    g_runtime = nullptr;   // never touch a runtime from here
    g_shot = SHOT_IDLE; g_shot_rt = nullptr;   // a screenshot in flight is dropped
    if (g_window_frames) g_avg_ms = g_window_ms_sum / static_cast<double>(g_window_frames);
    // The last text is written here, not by the writer thread: at process
    // exit that thread is already gone. The writer is told to stop first.
    InterlockedExchange(&g_hb_stop, 1);
    if (g_hb_event != nullptr) SetEvent(g_hb_event);
    write_heartbeat("shutdown");
    ReleaseSRWLockExclusive(&g_lock);
    reshade::unregister_overlay("DLSS 5 Autopilot", on_overlay);
    reshade::unregister_addon(addon_module, reshade_module);
    g_registered = false;
}

BOOL APIENTRY DllMain(HMODULE module, DWORD reason, LPVOID)
{
    if (reason == DLL_PROCESS_ATTACH)
        DisableThreadLibraryCalls(module);
    return TRUE;
}
