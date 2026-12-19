import React from "react";
import { AbsoluteFill, Easing, interpolate, staticFile, useCurrentFrame } from "remotion";
import { Phone } from "./Phone";
import { Amount, C, Confirm, Home, Receive, Scan, Txs } from "./screens";

export const DURATION = 1560;
const T_SEND = 120, T_RECV = 600, T_SPLIT = 1050, T_SCAN = 1230, T_OUT = 1410;

const ease = Easing.inOut(Easing.cubic);
const kf = (f: number, pts: [number, number][]) =>
  interpolate(f, pts.map((p) => p[0]), pts.map((p) => p[1]), { easing: ease, extrapolateLeft: "clamp", extrapolateRight: "clamp" });

const Caption = ({ f, from, to, side, title, sub }: { f: number; from: number; to: number; side: "left" | "right"; title: string; sub: string }) => {
  const o = kf(f, [[from, 0], [from + 15, 1], [to - 15, 1], [to, 0]]);
  const dy = kf(f, [[from, 24], [from + 15, 0]]);
  return (
    <div style={{ position: "absolute", top: 250, [side]: 90, width: 400, opacity: o, transform: `translateY(${dy}px)`, textAlign: side === "left" ? "left" : "left" }}>
      <div style={{ fontFamily: "Inter", fontWeight: 700, fontSize: 52, lineHeight: 1.05, color: C.text }}>{title}</div>
      <div style={{ fontFamily: "Inter", fontSize: 22, color: C.muted, marginTop: 16, lineHeight: 1.4 }}>{sub}</div>
    </div>
  );
};

const Screen = ({ f }: { f: number }) => {
  if (f < T_SEND) return <Home f={f} />;
  if (f < T_RECV) {
    const t = f - T_SEND;
    if (t < 60) return <Home f={f} pressSend={t > 45} />;
    if (t < 260) {
      const full = "21,000";
      const typed = full.slice(0, Math.max(0, Math.min(full.length, Math.floor((t - 80) / 8) + 1)));
      const fiat = (t >= 170 && t < 215);
      return <Amount typed={t < 80 ? "" : typed} fiat={fiat} pressSend={t > 245} />;
    }
    const m = t >= 320 && t < 350 ? "LNURL" : "BIP-353";
    return <Confirm method={m} paying={t >= 380 && t < 420} paid={t >= 420} />;
  }
  if (f < T_SPLIT) {
    const t = f - T_RECV;
    if (t < 130) return <Receive mode="Reusable" seconds={0} expired={false} />;
    const tick = (t - 130);
    if (t < 340) {
      const secs = Math.max(0, 59 - Math.floor(tick / 7));
      return <Receive mode="Single use" seconds={secs} expired={secs === 0} regenPressed={false} />;
    }
    if (t < 365) return <Receive mode="Single use" seconds={0} expired regenPressed={t > 350} />;
    return <Receive mode="Single use" seconds={Math.max(0, 59 - Math.floor((t - 365) / 7))} expired={false} />;
  }
  if (f < T_SCAN) return <Txs shown={Math.min(4, 1 + Math.floor((f - T_SPLIT - 10) / 12))} />;
  if (f < T_OUT) return <Scan t={f - T_SCAN} />;
  return <Home f={f} />;
};

export const Video = () => {
  const f = useCurrentFrame();
  const rotY = kf(f, [[0, -80], [100, -14], [T_SEND, -18], [T_RECV - 30, -18], [T_RECV + 20, 18], [T_SPLIT - 30, 18], [T_SPLIT + 20, -18], [T_SCAN - 30, -18], [T_SCAN + 20, 18], [T_OUT - 30, 18], [T_OUT + 20, -14], [DURATION - 20, -30]]);
  const rotX = kf(f, [[0, 14], [100, 6], [DURATION, 6]]);
  const x = kf(f, [[0, 280], [T_RECV - 30, 280], [T_RECV + 20, -280], [T_SPLIT - 30, -280], [T_SPLIT + 20, 280], [T_SCAN - 30, 280], [T_SCAN + 20, -280], [T_OUT - 30, -280], [T_OUT + 20, 280]]);
  const scale = kf(f, [[0, 0.6], [80, 1]]);
  const y = 0;
  const bgShift = kf(f, [[0, 0], [DURATION, 1]]);
  const introO = kf(f, [[0, 0], [20, 1], [95, 1], [120, 0]]);
  const outO = kf(f, [[T_OUT + 20, 0], [T_OUT + 50, 1], [DURATION, 1]]);
  return (
    <AbsoluteFill style={{ background: `radial-gradient(900px 600px at ${30 + bgShift * 40}% 30%, #12383a 0%, #0b1012 60%, #07090a 100%)` }}>
      <style>{`
        @font-face{font-family:Inter;src:url(${staticFile("inter-latin-wght-normal.woff2")});font-weight:100 900}
        @font-face{font-family:Manrope;src:url(${staticFile("manrope.ttf")});font-weight:200 800}
        @font-face{font-family:Allod;src:url(${staticFile("AllodGeometric-Regular.woff2")})}
      `}</style>
      <div style={{ position: "absolute", left: 0, right: 0, top: 600, height: 60, background: "radial-gradient(closest-side, rgba(0,0,0,.5), transparent)", transform: `translateX(${x}px)` }} />
      <Phone rotY={rotY} rotX={rotX} x={x} y={y} scale={scale}><Screen f={f} /></Phone>
      <div style={{ position: "absolute", top: 230, left: 90, width: 560, textAlign: "left", opacity: introO, fontFamily: "Inter", fontWeight: 700, color: C.text }}>
        <div style={{ fontSize: 30, color: C.orange }}>Allod for Android 0.6.0</div>
        <div style={{ fontSize: 88, lineHeight: 1.05 }}>What's new?</div>
      </div>
      <Caption f={f} from={T_SEND + 10} to={T_SEND + 255} side="left" title="Big, easy amounts" sub="Large digits, the other unit underneath, one tap to switch. Starts in fiat when your balance does." />
      <Caption f={f} from={T_SEND + 265} to={T_RECV - 10} side="left" title="BIP-353 or LNURL" sub="A Lightning address that speaks both? You pick which one pays." />
      <Caption f={f} from={T_RECV + 10} to={T_RECV + 300} side="right" title="Receive, on one screen" sub="Reusable addresses and offers, or a single-use invoice. The code fits the screen." />
      <Caption f={f} from={T_RECV + 300} to={T_SPLIT - 10} side="right" title="Invoices that expire" sub="See how long one can still be paid. Expired? One tap for a fresh one." />
      <Caption f={f} from={T_SPLIT + 10} to={T_SCAN - 10} side="left" title="Split notes" sub="Payments from a prism split show their note right in the list." />
      <Caption f={f} from={T_SCAN + 10} to={T_OUT - 10} side="right" title="A faster camera" sub="The Android camera reads QR codes in motion, dense ones included." />
      <div style={{ position: "absolute", top: 250, left: 90, width: 560, textAlign: "left", opacity: outO, fontFamily: "Inter", fontWeight: 700, color: C.text }}>
        <div style={{ fontSize: 64 }}>Allod 0.6.0</div>
        <div style={{ fontFamily: "Inter", fontSize: 24, color: C.muted, marginTop: 8 }}>Android and Linux desktop<br />Zapstore · allod.me</div>
      </div>
    </AbsoluteFill>
  );
};
