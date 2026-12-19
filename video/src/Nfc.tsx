import React from "react";
import { AbsoluteFill, Easing, Img, interpolate, staticFile, useCurrentFrame } from "remotion";
import { Phone } from "./Phone";
import { C, Qr } from "./screens";

export const NFC_DURATION = 720;
const font = "Manrope, sans-serif";
const S = 0.9, TILT = 12, X_TOUCH = 180, X_HOLD = X_TOUCH + 22, X_FAR = 560;
const T_APPROACH = 90, T_TOUCH = 210, T_PAY = 270, T_FLIGHT = 340, T_FLIGHT_LEN = 110, T_DONE = T_FLIGHT + T_FLIGHT_LEN, T_PART = 560, T_OUTRO = 600;

const ease = Easing.inOut(Easing.cubic);
const kf = (f: number, pts: [number, number][]) =>
  interpolate(f, pts.map((p) => p[0]), pts.map((p) => p[1]), { easing: ease, extrapolateLeft: "clamp", extrapolateRight: "clamp" });
const cl = (v: number) => Math.max(0, Math.min(1, v));

/** Phone-local point (origin at the phone's centre) to stage coordinates. */
const toStage = (side: -1 | 1, lx: number, ly: number, x: number, rot: number) => {
  const th = (side * -TILT * rot * Math.PI) / 180 * -1; // left +TILT, right -TILT
  const t = (side === -1 ? TILT : -TILT) * rot * Math.PI / 180;
  void th;
  const px = lx * S, py = ly * S;
  return { x: 640 + side * x + px * Math.cos(t) - py * Math.sin(t), y: 360 + px * Math.sin(t) + py * Math.cos(t) };
};

const Bar = ({ title }: { title: string }) => (
  <div style={{ padding: "18px 18px 8px", color: C.text, fontFamily: font }}>
    <div style={{ fontSize: 11, color: C.muted, display: "flex", justifyContent: "space-between", marginBottom: 14 }}><span>9:41</span><span>●●● ▮</span></div>
    <div style={{ fontSize: 18, fontWeight: 600 }}>{title}</div>
  </div>
);

const Digits = ({ mask, ghost = 0, children }: { mask?: string; ghost?: number; children: React.ReactNode }) => (
  <div style={{ position: "relative", textAlign: "center", fontFamily: font, color: C.text }}>
    {ghost > 0 && <div style={{ position: "absolute", inset: 0, opacity: ghost }}>{children}</div>}
    <div style={{ WebkitMaskImage: mask, maskImage: mask }}>{children}</div>
  </div>
);
const Amt = () => (
  <>
    <div style={{ fontSize: 56, fontWeight: 800, letterSpacing: -1, lineHeight: "64px" }}>21,000</div>
    <div style={{ fontSize: 18, fontWeight: 600, color: C.muted }}>sats</div>
  </>
);
const wear = (p: number) => `linear-gradient(to bottom, transparent ${p * 100 - 12}%, black ${p * 100 + 12}%)`;
const build = (p: number) => `linear-gradient(to top, black ${p * 100 - 12}%, transparent ${p * 100 + 12}%)`;

/** The amount as the app writes it (AmountDisplay, sats): drawn at the spot where its animation puts it. */
const RealAmt = ({ cy }: { cy: number }) => (
  <div style={{ position: "absolute", left: 0, right: 0, top: cy - 20, height: 40, display: "flex", justifyContent: "center", alignItems: "flex-end", fontFamily: font, whiteSpace: "pre" }}>
    <span style={{ fontSize: 34, lineHeight: "40px", fontWeight: 700, letterSpacing: -0.76, fontFeatureSettings: '"tnum"', color: "#e3e7ea" }}>21,000</span>
    <span style={{ fontSize: 16.7, fontWeight: 700, color: "#a3adb6", paddingBottom: 6, marginLeft: 4 }}>sats</span>
  </div>
);

const Wave = ({ on }: { on: boolean }) => (
  <div style={{ display: "flex", alignItems: "center", justifyContent: "center", gap: 8, fontSize: 13, color: on ? C.teal : C.muted, fontFamily: font, fontWeight: 600 }}>
    <svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round"><path d="M5 8a6 6 0 0 1 0 8M9 5a10 10 0 0 1 0 14M13 8a6 6 0 0 1 0 8" /></svg>
    NFC on · hold phones together
  </div>
);

const LAST = 520;
/** The app's own TravelingAmount and TapLight, rendered frame by frame from the branch (see scripts in the repo notes). */
const Real = ({ who, f }: { who: "payer" | "payee"; f: number }) => {
  const n = Math.min(f, LAST);
  if (n < T_TOUCH - 20) return null;
  return <Img src={staticFile(`frames/${who}/${String(n).padStart(4, "0")}.png`)} style={{ position: "absolute", inset: 0, width: "100%", height: "100%" }} />;
};

/** Before the tap: a code on screen (drawn). From the tap on, the app's own waiting/received screen. */
const Payee = ({ f }: { f: number }) => {
  if (f >= T_PAY + 15) return <div style={{ position: "absolute", inset: 0, background: "#0e1214" }}><Real who="payee" f={f} /></div>;
  return (
    <div style={{ height: "100%", color: C.text, fontFamily: font }}>
      <Bar title="Receive" />
      <div style={{ display: "flex", justifyContent: "center", marginTop: 6 }}><Qr text="lno1qgsyxjtl6luzd9t3pr62xr7eeznmy2g9a7z5m4lq5vunwr8vke5h0a7sz8e7e9l2" size={150} /></div>
      <div style={{ marginTop: 14 }}><Wave on={f >= T_APPROACH} /></div>
      <RealAmt cy={325} />
      <Real who="payee" f={f} />
    </div>
  );
};

/** Before Pay is pressed: the confirm screen (drawn). Then the app's own Sending and Paid screens. */
const Payer = ({ f }: { f: number }) => {
  if (f < T_TOUCH) {
    return (
      <div style={{ height: "100%", color: C.text, fontFamily: font }}>
        <Bar title="allod" />
        <div style={{ textAlign: "center", marginTop: 120 }}>
          <div style={{ fontSize: 44, fontWeight: 800 }}>21,000<span style={{ fontSize: 18, color: C.muted }}> sats</span></div>
          <div style={{ fontSize: 16, color: C.muted, marginTop: 4 }}>$19.66</div>
        </div>
      </div>
    );
  }
  if (f >= T_PAY) return <div style={{ position: "absolute", inset: 0, background: "#0e1214" }}><Real who="payer" f={f} /></div>;
  const pressed = f >= T_PAY - 8;
  return (
    <div style={{ height: "100%", color: C.text, fontFamily: font, position: "relative" }}>
      <Bar title="Confirm payment" />
      <div style={{ padding: "0 18px", fontSize: 13, color: C.muted }}>To <span style={{ color: C.text }}>you@allod.me</span> · tapped</div>
      <RealAmt cy={278} />
      <div style={{ position: "absolute", left: 18, right: 18, bottom: 28 }}>
        <div style={{ background: C.teal, color: "#04201c", borderRadius: 14, padding: "13px 0", textAlign: "center", fontWeight: 700, fontSize: 15, transform: pressed ? "scale(.96)" : "none" }}>Pay</div>
      </div>
      <Real who="payer" f={f} />
    </div>
  );
};

export const Nfc = () => {
  const f = useCurrentFrame();
  // Approach slowly, bump at the tap (contact at T_TOUCH, where the glow starts), then rest a little apart.
  const easeOut = Easing.out(Easing.cubic), easeIn = Easing.in(Easing.quad);
  const seg = (a: number, b: number, from: number, to: number, e: (t: number) => number) => from + (to - from) * e(cl((f - a) / (b - a)));
  const X_NEAR = X_TOUCH + 18;
  let x = X_FAR;
  if (f >= T_PART) x = X_HOLD + (X_FAR - X_HOLD) * ease(cl((f - T_PART) / 50));
  else if (f >= T_TOUCH) x = seg(T_TOUCH, T_TOUCH + 14, X_TOUCH, X_HOLD, easeOut);
  else if (f >= T_TOUCH - 8) x = seg(T_TOUCH - 8, T_TOUCH, X_NEAR, X_TOUCH, easeIn);
  else x = seg(T_APPROACH, T_TOUCH - 8, X_FAR, X_NEAR, easeOut);
  const rot = f >= T_PART ? 1 - ease(cl((f - T_PART) / 50)) : kf(f, [[T_APPROACH, 0], [T_TOUCH - 8, 1]]);
  const left = toStage(-1, 0, 0, x, rot), right = toStage(1, 0, 0, x, rot);
  void left; void right;
  const titleO = kf(f, [[0, 0], [15, 1], [75, 1], [100, 0]]);
  const capO = (a: number, b: number) => kf(f, [[a, 0], [a + 12, 1], [b - 12, 1], [b, 0]]);
  const outroO = kf(f, [[T_OUTRO, 0], [T_OUTRO + 25, 1]]);
  const phoneO = kf(f, [[T_OUTRO - 10, 1], [T_OUTRO + 20, 0]]);

  return (
    <AbsoluteFill style={{ background: "radial-gradient(900px 600px at 50% 30%, #12383a 0%, #0b1012 60%, #07090a 100%)", fontFamily: font }}>
      <style>{`@font-face{font-family:Manrope;src:url(${staticFile("manrope.ttf")});font-weight:200 800}`}</style>
      <div style={{ opacity: phoneO }}>
        <Phone rotY={0} rotX={0} rotZ={TILT * rot} x={-x} y={0} scale={S}><Payee f={f} /></Phone>
        <Phone rotY={0} rotX={0} rotZ={-TILT * rot} x={x} y={0} scale={S}><Payer f={f} /></Phone>
      </div>
      <div style={{ position: "absolute", top: 230, width: "100%", textAlign: "center", opacity: titleO, color: C.text, fontWeight: 800 }}>
        <div style={{ fontSize: 28, color: C.orange }}>Coming soon · Allod for Android</div>
        <div style={{ fontSize: 96, lineHeight: 1.05 }}>Tap to pay</div>
      </div>
      {[[T_APPROACH, T_TOUCH, "Receive with a code on screen"], [T_TOUCH, T_FLIGHT, "Hold the phones together"], [T_FLIGHT, T_PART, "The amount travels from one phone to the other"]].map(([a, b, t]) => (
        <div key={t as string} style={{ position: "absolute", bottom: 34, width: "100%", textAlign: "center", fontSize: 26, fontWeight: 700, color: C.text, opacity: capO(a as number, b as number) }}>{t}</div>
      ))}
      <div style={{ position: "absolute", top: 220, width: "100%", textAlign: "center", opacity: outroO, color: C.text, fontWeight: 800 }}>
        <div style={{ fontSize: 28, color: C.orange }}>Coming soon</div>
        <div style={{ fontSize: 80, lineHeight: 1.05 }}>Pay and get paid<br />by tapping phones</div>
        <div style={{ fontSize: 22, color: C.muted, fontWeight: 500, marginTop: 20 }}>NFC in Allod for Android · allod.me</div>
      </div>
    </AbsoluteFill>
  );
};
