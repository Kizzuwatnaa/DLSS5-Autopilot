// DLSS5_HighlightProtect.fx
//
// SPDX-License-Identifier: MIT
// Copyright (c) 2026 DLSS 5 Autopilot contributors
// Part of DLSS5-Autopilot (https://github.com/Kizzuwatnaa/DLSS5-Autopilot),
// under the MIT licence in its LICENSE file. Written for this project; no
// third-party code.
//
// Soft-clips the highlights a neural-rendering pass pushes to white. It runs
// AFTER the neural pass:
//
//   feeder route  DLSS5_HighlightProtect_Before sits above DLSS5_Feed and keeps
//                 the frame as it was before the pass; DLSS5_HighlightProtect
//                 sits below DLSS5_Feed (the feed add-on runs DLSS 5 right after
//                 the DLSS5_Feed technique, and everything below it is applied
//                 to the neural output). Only the brightness the pass ADDED
//                 above the threshold is pulled back: a highlight that was
//                 already white in the game's own frame stays white.
//   bridge route  the pass runs inside the game's frame, before any ReShade
//                 effect, so there is no "before" to compare with: Use the frame
//                 before the pass is off and every highlight above the
//                 threshold goes through the same soft shoulder.
//
// Brightness is scaled as a whole (by luma), so a clipped highlight comes
// back with its hue instead of turning grey or yellow. SDR only: on an HDR
// back buffer (scRGB, HDR10) the effect passes the frame through untouched.
//
// Self-contained on purpose: no ReShade.fxh, so it compiles in a Shaders
// folder that holds nothing else.

#ifndef BUFFER_COLOR_SPACE
    #define BUFFER_COLOR_SPACE 1
#endif

uniform float HP_Strength <
    ui_type = "slider"; ui_min = 0.0; ui_max = 1.0; ui_step = 0.01;
    ui_label = "Strength";
    ui_tooltip = "How far a blown highlight is pulled back onto the soft shoulder. 0 changes nothing.";
> = 0.5;

uniform float HP_Threshold <
    ui_type = "slider"; ui_min = 0.5; ui_max = 0.98; ui_step = 0.01;
    ui_label = "Threshold";
    ui_tooltip = "Brightness where the shoulder starts. Lower protects more of the picture.";
> = 0.8;

uniform bool HP_UseBefore <
    ui_label = "Use the frame before the pass";
    ui_tooltip = "Feeder route: compare with the frame DLSS5_HighlightProtect_Before kept, and only "
                 "pull back what the neural pass added. Needs that technique above DLSS5_Feed.";
> = true;

texture HP_BackBufferTex : COLOR;
sampler HP_BackBuffer { Texture = HP_BackBufferTex; };

texture HP_BeforeTex { Width = BUFFER_WIDTH; Height = BUFFER_HEIGHT; Format = RGBA8; };
sampler HP_Before { Texture = HP_BeforeTex; };

void VS_HP(in uint id : SV_VertexID, out float4 pos : SV_Position, out float2 uv : TEXCOORD)
{
    uv.x = (id == 2) ? 2.0 : 0.0;
    uv.y = (id == 1) ? 2.0 : 0.0;
    pos = float4(uv * float2(2.0, -2.0) + float2(-1.0, 1.0), 0.0, 1.0);
}

float HP_Luma(float3 c)
{
    return dot(c, float3(0.2126, 0.7152, 0.0722));
}

// The shoulder: the identity below t, and above it a curve that leaves t with
// slope 1 and approaches t + k (k = 1 - t) without ever reaching it.
float HP_Shoulder(float l, float t)
{
    float k = max(1.0 - t, 1e-4);
    return l <= t ? l : t + k * (1.0 - exp(-(l - t) / k));
}

float4 PS_HP_Before(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target
{
    return tex2D(HP_BackBuffer, uv);
}

float4 PS_HP(float4 pos : SV_Position, float2 uv : TEXCOORD) : SV_Target
{
    float4 nr = tex2D(HP_BackBuffer, uv);
#if BUFFER_COLOR_SPACE > 1
    return nr;
#else
    float t = HP_Threshold;
    float l = HP_Luma(nr.rgb);
    if (HP_Strength <= 0.0 || l <= t)
        return nr;
    float target = HP_Shoulder(l, t);
    if (HP_UseBefore)
    {
        // never darker than the game's own frame was: only what the pass
        // added above the threshold is taken back
        float before = HP_Luma(tex2D(HP_Before, uv).rgb);
        target = min(l, max(target, before));
    }
    float scale = target / max(l, 1e-4);
    return float4(lerp(nr.rgb, nr.rgb * scale, HP_Strength), nr.a);
#endif
}

technique DLSS5_HighlightProtect_Before <
    ui_tooltip = "Keeps the frame before DLSS 5 for DLSS5_HighlightProtect. Place it above DLSS5_Feed.";
>
{
    pass
    {
        VertexShader = VS_HP;
        PixelShader = PS_HP_Before;
        RenderTarget = HP_BeforeTex;
    }
}

technique DLSS5_HighlightProtect <
    ui_tooltip = "Soft-clips the highlights DLSS 5 blows out. Place it below DLSS5_Feed.";
>
{
    pass
    {
        VertexShader = VS_HP;
        PixelShader = PS_HP;
    }
}
