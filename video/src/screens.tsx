import React from "react";
import QRCode from "qrcode";

export const C = { bg: "#0e1214", card: "#171d20", line: "#2a3236", text: "#f1f3f2", muted: "#8b979c", teal: "#2dd4bf", orange: "#ff9c0a", green: "#4ade80", red: "#f87171" };
const font = "Manrope, sans-serif";

const Bar = ({ title }: { title: string }) => (
  <div style={{ padding: "18px 18px 8px", color: C.text, fontFamily: font }}>
    <div style={{ fontSize: 11, color: C.muted, display: "flex", justifyContent: "space-between", marginBottom: 14 }}><span>9:41</span><span>●●● ▮</span></div>
    <div style={{ fontSize: 18, fontWeight: 600 }}>{title}</div>
  </div>
);

export const Qr = ({ text, size, fade = 1 }: { text: string; size: number; fade?: number }) => {
  const q = QRCode.create(text, { errorCorrectionLevel: "L" });
  const n = q.modules.size;
  const d = q.modules.data;
  const cells: React.ReactNode[] = [];
  for (let y = 0; y < n; y++) for (let x = 0; x < n; x++) if (d[y * n + x]) cells.push(<rect key={`${x}-${y}`} x={x} y={y} width={1.02} height={1.02} />);
  return (
    <div style={{ width: size, height: size, background: "#fff", borderRadius: 14, padding: 10, boxSizing: "border-box", opacity: fade }}>
      <svg viewBox={`0 0 ${n} ${n}`} width="100%" height="100%" fill="#000" shapeRendering="crispEdges">{cells}</svg>
    </div>
  );
};

const Btn = ({ children, bg = C.teal, color = "#04201c", pressed = false }: { children: React.ReactNode; bg?: string; color?: string; pressed?: boolean }) => (
  <div style={{ background: bg, color, fontWeight: 600, fontSize: 15, textAlign: "center", padding: "13px 0", borderRadius: 14, fontFamily: font, transform: pressed ? "scale(.96)" : "none", opacity: pressed ? .85 : 1 }}>{children}</div>
);

const Ic = ({ d, size = 24 }: { d: string; size?: number }) => (
  <svg width={size} height={size} viewBox="0 0 24 24" fill="currentColor"><path d={d} /></svg>
);
const HISTORY = "M13,3c-4.97,0 -9,4.03 -9,9L1,12l3.89,3.89 0.07,0.14L9,12L6,12c0,-3.87 3.13,-7 7,-7s7,3.13 7,7 -3.13,7 -7,7c-1.93,0 -3.68,-0.79 -4.94,-2.06l-1.42,1.42C8.27,19.99 10.51,21 13,21c4.97,0 9,-4.03 9,-9s-4.03,-9 -9,-9zM12,8v5l4.28,2.54 0.72,-1.21 -3.5,-2.08L13.5,8L12,8z";
const SETTINGS = "M19.14,12.94c0.04,-0.3 0.06,-0.61 0.06,-0.94c0,-0.32 -0.02,-0.64 -0.07,-0.94l2.03,-1.58c0.18,-0.14 0.23,-0.41 0.12,-0.61l-1.92,-3.32c-0.12,-0.22 -0.37,-0.29 -0.59,-0.22l-2.39,0.96c-0.5,-0.38 -1.03,-0.7 -1.62,-0.94L14.4,2.81c-0.04,-0.24 -0.24,-0.41 -0.48,-0.41h-3.84c-0.24,0 -0.43,0.17 -0.47,0.41L9.25,5.35C8.66,5.59 8.12,5.92 7.63,6.29L5.24,5.33c-0.22,-0.08 -0.47,0 -0.59,0.22L2.74,8.87C2.62,9.08 2.66,9.34 2.86,9.48l2.03,1.58C4.84,11.36 4.8,11.69 4.8,12s0.02,0.64 0.07,0.94l-2.03,1.58c-0.18,0.14 -0.23,0.41 -0.12,0.61l1.92,3.32c0.12,0.22 0.37,0.29 0.59,0.22l2.39,-0.96c0.5,0.38 1.03,0.7 1.62,0.94l0.36,2.54c0.05,0.24 0.24,0.41 0.48,0.41h3.84c0.24,0 0.44,-0.17 0.47,-0.41l0.36,-2.54c0.59,-0.24 1.13,-0.56 1.62,-0.94l2.39,0.96c0.22,0.08 0.47,0 0.59,-0.22l1.92,-3.32c0.12,-0.22 0.07,-0.47 -0.12,-0.61L19.14,12.94zM12,15.6c-1.98,0 -3.6,-1.62 -3.6,-3.6s1.62,-3.6 3.6,-3.6s3.6,1.62 3.6,3.6S13.98,15.6 12,15.6z";
const ARROW_UP = "M4,12l1.41,1.41L11,7.83V20h2V7.83l5.58,5.59L20,12l-8,-8 -8,8z";
const ARROW_DOWN = "M20,12l-1.41,-1.41L13,16.17V4h-2v12.17l-5.58,-5.59L4,12l8,8 8,-8z";

const LogoTile = ({ size }: { size: number }) => (
  <svg width={size} height={size} viewBox="0 0 1024 1024">
    <defs>
      <radialGradient id="lg" cx="65%" cy="12%" r="105%" gradientUnits="objectBoundingBox">
        <stop offset="0" stopColor="#009F96" /><stop offset=".55" stopColor="#007B76" /><stop offset="1" stopColor="#004C49" />
      </radialGradient>
    </defs>
    <rect width="1024" height="1024" rx="287" fill="url(#lg)" />
    <g transform="translate(102.4 102.4) scale(.8)">
      <circle cx="512" cy="237" r="91" fill="#FF9C0A" />
      <path fill="#F7F6F0" fillRule="evenodd" d="M462,348H562L846,785H706L512,486L318,785H178Z" />
      <path fill="#F7F6F0" d="M450,645H574L581,785H443Z" />
    </g>
  </svg>
);

/** The real Home screen (HomeScreen.kt, dark scheme), laid out in dp and scaled to the phone. */
export const Home = ({ pressSend, pressReceive, f = 0 }: { pressSend?: boolean; pressReceive?: boolean; f?: number }) => {
  const K = 0.76, WD = 360, HD = 781;
  const breath = 0.5 - 0.5 * Math.cos((f / 60) * Math.PI); // 2 s up, 2 s down
  const strength = Math.min(0.6, 0.22 * (0.72 + 0.33 * breath));
  const radius = 170 * (0.88 + 0.18 * breath);
  const u = 0.42; // dp per logo unit
  return (
    <div style={{ width: WD, height: HD, transform: `scale(${K})`, transformOrigin: "0 0", background: "#0e1214", color: "#e3e7ea", fontFamily: font, position: "relative" }}>
      <div style={{ height: 24 }} />
      <div style={{ height: 64, display: "flex", alignItems: "center", paddingLeft: 16, paddingRight: 4 }}>
        <LogoTile size={32} />
        <span style={{ fontFamily: "Allod", fontSize: 24, color: "#f7f6f0", marginLeft: 10 }}>allod</span>
        <span style={{ flex: 1 }} />
        {[HISTORY, SETTINGS].map((d) => (
          <span key={d} style={{ width: 48, height: 48, display: "flex", alignItems: "center", justifyContent: "center" }}><Ic d={d} /></span>
        ))}
      </div>
      <div style={{ position: "absolute", top: 88, bottom: 104, left: 0, right: 0, display: "flex", flexDirection: "column", alignItems: "center", justifyContent: "center" }}>
        <div style={{ position: "relative", display: "flex", flexDirection: "column", alignItems: "center", padding: "8px 16px" }}>
          <svg style={{ position: "absolute", left: "50%", top: "50%", overflow: "visible", pointerEvents: "none" }} width="1" height="1">
            <defs>
              <radialGradient id="sun" r=".5">
                <stop offset="0" stopColor="#FF9C0A" stopOpacity={strength} />
                <stop offset=".35" stopColor="#FF9C0A" stopOpacity={strength * 0.55} />
                <stop offset=".7" stopColor="#FF9C0A" stopOpacity={strength * 0.15} />
                <stop offset="1" stopColor="#FF9C0A" stopOpacity="0" />
              </radialGradient>
              <filter id="gb" x="-30%" y="-30%" width="160%" height="160%"><feGaussianBlur stdDeviation={12 / u} /></filter>
            </defs>
            <g transform={`scale(${u}) translate(-512 -237)`}>
              <path d="M462,348H562L846,785H706L512,486L318,785H178Z" fill="#F7F6F0" fillOpacity=".13" filter="url(#gb)" />
            </g>
            <circle r={radius} fill="url(#sun)" />
          </svg>
          <div style={{ position: "relative", display: "flex", alignItems: "flex-end" }}>
            <span style={{ fontSize: 64, lineHeight: "72px", fontWeight: 800, letterSpacing: -1, fontFeatureSettings: '"tnum"' }}>184,200</span>
            <span style={{ fontSize: 22, fontWeight: 700, color: "#a3adb6", paddingBottom: 12, marginLeft: 6 }}> sats</span>
          </div>
          <div style={{ position: "relative", fontSize: 20, fontWeight: 600, color: "#a3adb6" }}>$172.40</div>
        </div>
        <div style={{ marginTop: 12, fontSize: 14, color: "#a3adb6" }}>you@allod.me</div>
      </div>
      <div style={{ position: "absolute", left: 0, right: 0, bottom: 0, padding: "20px 20px 20px", display: "flex", gap: 12 }}>
        <div style={{ flex: 1, height: 64, borderRadius: 20, background: "#2A3B3A", color: "#DCE9E7", display: "flex", alignItems: "center", justifyContent: "center", gap: 8, fontSize: 16, fontWeight: 600, transform: pressReceive ? "scale(.96)" : "none" }}>
          <Ic d={ARROW_DOWN} />Receive
        </div>
        <div style={{ flex: 1, height: 64, borderRadius: 20, background: "linear-gradient(135deg, #26B5A9, #2F6FA8)", color: "#fff", display: "flex", alignItems: "center", justifyContent: "center", gap: 8, fontSize: 16, fontWeight: 600, transform: pressSend ? "scale(.96)" : "none" }}>
          <Ic d={ARROW_UP} />Send
        </div>
      </div>
    </div>
  );
};

/** Amount screen: `typed` digits, `fiat` flips the big number and the line under it. */
export const Amount = ({ typed, fiat, pressSend }: { typed: string; fiat: boolean; pressSend?: boolean }) => {
  const sats = Number((typed || "0").replace(/,/g, ""));
  const grouped = Number(typed.replace(/,/g, "") || 0).toLocaleString("en-US");
  const usd = (sats * 0.000936).toFixed(2);
  const big = fiat ? `$${usd}` : grouped;
  const small = fiat ? `${grouped} sats` : `≈ $${usd}`;
  return (
    <div style={{ fontFamily: font, color: C.text, height: "100%" }}>
      <Bar title="Send" />
      <div style={{ padding: "0 18px", fontSize: 13, color: C.muted, marginTop: 6 }}>To <span style={{ color: C.text }}>alice@allod.me</span></div>
      <div style={{ textAlign: "center", marginTop: 90 }}>
        <div style={{ fontSize: 62, fontWeight: 700, letterSpacing: -1 }}>{big}<span style={{ borderRight: `3px solid ${C.teal}`, marginLeft: 2 }} /></div>
        <div style={{ fontSize: 15, color: C.muted, marginTop: 6 }}>{fiat ? "USD" : "sats"} · {small} ⇅</div>
      </div>
      <div style={{ position: "absolute", left: 18, right: 18, bottom: 28 }}><Btn pressed={pressSend}>Continue</Btn></div>
    </div>
  );
};

export const Confirm = ({ method, paying, paid }: { method: "BIP-353" | "LNURL"; paying: boolean; paid: boolean }) => (
  <div style={{ fontFamily: font, color: C.text, height: "100%" }}>
    <Bar title="Confirm payment" />
    {paid ? (
      <div style={{ textAlign: "center", marginTop: 130 }}>
        <div style={{ width: 90, height: 90, borderRadius: 45, background: C.green, color: "#052e16", fontSize: 52, lineHeight: "90px", margin: "0 auto" }}>✓</div>
        <div style={{ fontSize: 24, fontWeight: 700, marginTop: 20 }}>Paid</div>
        <div style={{ color: C.muted, marginTop: 6, fontSize: 14 }}>21,000 sats · alice@allod.me</div>
      </div>
    ) : (
      <div style={{ padding: "0 18px" }}>
        {[["Amount", "21,000 sats"], ["To", "alice@allod.me"], ["Fee", "≈ 1 sat"]].map(([k, v]) => (
          <div key={k} style={{ display: "flex", justifyContent: "space-between", padding: "13px 0", borderBottom: `1px solid ${C.line}`, fontSize: 14 }}><span style={{ color: C.muted }}>{k}</span><span>{v}</span></div>
        ))}
        <div style={{ display: "flex", justifyContent: "space-between", alignItems: "center", padding: "13px 0", fontSize: 14 }}>
          <span style={{ color: C.muted }}>Type</span>
          <span style={{ display: "flex", background: C.card, borderRadius: 999, padding: 3, opacity: paying ? .5 : 1 }}>
            {(["BIP-353", "LNURL"] as const).map((m) => (
              <span key={m} style={{ padding: "5px 11px", borderRadius: 999, fontSize: 12, fontWeight: 600, background: m === method ? C.teal : "transparent", color: m === method ? "#04201c" : C.muted }}>{m}</span>
            ))}
          </span>
        </div>
        <div style={{ position: "absolute", left: 18, right: 18, bottom: 28 }}><Btn pressed={paying}>{paying ? "Paying…" : "Pay"}</Btn></div>
      </div>
    )}
  </div>
);

export const Receive = ({ mode, seconds, expired, regenPressed }: { mode: "Reusable" | "Single use"; seconds: number; expired: boolean; regenPressed?: boolean }) => (
  <div style={{ fontFamily: font, color: C.text, height: "100%" }}>
    <Bar title="Receive" />
    <div style={{ display: "flex", margin: "0 18px", background: C.card, borderRadius: 999, padding: 3 }}>
      {(["Reusable", "Single use"] as const).map((m) => (
        <span key={m} style={{ flex: 1, textAlign: "center", padding: "7px 0", borderRadius: 999, fontSize: 13, fontWeight: 600, background: m === mode ? C.teal : "transparent", color: m === mode ? "#04201c" : C.muted }}>{m}</span>
      ))}
    </div>
    <div style={{ display: "flex", justifyContent: "center", marginTop: 22, position: "relative" }}>
      <Qr text={mode === "Reusable" ? "lno1qgsyxjtl6luzd9t3pr62xr7eeznmy2g9a7z5m4lq5vunw" + "r8vke5h0a7sz8e7e9l2" : `lnbc210000n1pn${expired ? "old" : "new"}9xzq2allodinvoicedemo4kv8q8z0z`} size={190} fade={expired ? .18 : 1} />
      {expired && <div style={{ position: "absolute", top: 80, fontWeight: 700, fontSize: 18, color: C.red }}>Expired</div>}
    </div>
    <div style={{ textAlign: "center", marginTop: 14, fontSize: 13, color: expired ? C.red : C.muted }}>
      {mode === "Reusable" ? "you@allod.me · BOLT12 offer" : expired ? "Invoice expired" : `Pay within ${String(Math.floor(seconds / 60)).padStart(2, "0")}:${String(seconds % 60).padStart(2, "0")}`}
    </div>
    <div style={{ padding: "0 18px", marginTop: 16, display: "flex", gap: 10 }}>
      <div style={{ flex: 1 }}>{expired ? <Btn pressed={regenPressed}>New invoice, 21,000 sats</Btn> : <Btn bg={C.card} color={C.text}>Copy</Btn>}</div>
      {!expired && <div style={{ flex: 1 }}><Btn bg={C.card} color={C.text}>Share</Btn></div>}
    </div>
  </div>
);

export const Txs = ({ shown }: { shown: number }) => (
  <div style={{ fontFamily: font, color: C.text, height: "100%" }}>
    <Bar title="Transactions" />
    {[
      { n: "Split from alice@allod.me", s: "Thanks for the podcast!", a: "+840", i: true, k: 0 },
      { n: "Coffee", s: "1 h ago", a: "−4,500", i: false, k: 1 },
      { n: "Zap from a friend", s: "2 min ago", a: "+2,100", i: true, k: 2 },
      { n: "you@yourdomain.com", s: "Yesterday", a: "−21,000", i: false, k: 3 },
    ].map((t) => (
      <div key={t.n} style={{ display: "flex", alignItems: "center", gap: 12, padding: "12px 18px", borderBottom: `1px solid ${C.line}`, opacity: t.k < shown ? 1 : 0, background: t.k === 0 ? "rgba(45,212,191,.08)" : "transparent" }}>
        <span style={{ width: 32, height: 32, borderRadius: 16, background: C.card, textAlign: "center", lineHeight: "32px", color: t.i ? C.green : C.muted }}>{t.i ? "↓" : "↑"}</span>
        <span style={{ flex: 1, fontSize: 14 }}>{t.n}<br /><small style={{ color: C.muted, fontSize: 12 }}>{t.s}</small></span>
        <span style={{ color: t.i ? C.green : C.text, fontSize: 14, fontWeight: 600 }}>{t.a}</span>
      </div>
    ))}
  </div>
);

/** The scanner: a dense, moving code the camera locks onto. `t` frames since the scene began. */
export const Scan = ({ t }: { t: number }) => {
  const locked = t >= 95;
  const sway = locked ? 0 : 1;
  const dx = Math.sin(t / 7) * 34 * sway, dy = Math.cos(t / 9) * 22 * sway, rot = Math.sin(t / 11) * 9 * sway;
  const long = "nostr+walletconnect://6fc1f40917f737105a9d3c2e4b8a7f10c2d5e6a9b3f4c7d8e1a2b5c6d7e8f901?relay=wss%3A%2F%2Frelay.ditto.pub&relay=wss%3A%2F%2Frelay.primal.net&secret=0a1b2c3d4e5f60718293a4b5c6d7e8f9&lud16=you%40allod.me";
  const corner = (pos: React.CSSProperties) => (
    <div style={{ position: "absolute", width: 34, height: 34, borderColor: locked ? C.green : "#fff", borderStyle: "solid", borderWidth: 0, ...pos }} />
  );
  return (
    <div style={{ height: "100%", background: "#050708", fontFamily: font, color: C.text, position: "relative", overflow: "hidden" }}>
      <div style={{ position: "absolute", inset: 0, background: "radial-gradient(circle at 50% 45%, #1d2a2c, #050708 70%)" }} />
      <div style={{ position: "absolute", left: "50%", top: 250, marginLeft: -110 + dx, marginTop: -110 + dy, transform: `rotate(${rot}deg)`, filter: locked ? "none" : "blur(1.2px)" }}>
        <Qr text={long} size={220} />
      </div>
      <div style={{ position: "absolute", left: 30, right: 30, top: 118, height: 264 }}>
        {corner({ left: 0, top: 0, borderTopWidth: 4, borderLeftWidth: 4, borderTopLeftRadius: 14 })}
        {corner({ right: 0, top: 0, borderTopWidth: 4, borderRightWidth: 4, borderTopRightRadius: 14 })}
        {corner({ left: 0, bottom: 0, borderBottomWidth: 4, borderLeftWidth: 4, borderBottomLeftRadius: 14 })}
        {corner({ right: 0, bottom: 0, borderBottomWidth: 4, borderRightWidth: 4, borderBottomRightRadius: 14 })}
      </div>
      <div style={{ position: "absolute", top: 30, left: 18, fontSize: 18, fontWeight: 600 }}>Scan</div>
      <div style={{ position: "absolute", left: 18, right: 18, bottom: 40, textAlign: "center" }}>
        <div style={{ background: locked ? C.green : "rgba(255,255,255,.12)", color: locked ? "#052e16" : C.text, borderRadius: 14, padding: "13px 0", fontWeight: 600, fontSize: 15 }}>
          {locked ? "✓ Connection link found" : "Hold the code in view…"}
        </div>
      </div>
    </div>
  );
};
