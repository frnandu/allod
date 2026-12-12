import { unitLabel } from "../lib/format";
import "./AppPhones.css";

const TXS: { name: string; when: string; sats: number }[] = [
  { name: "Zap from a friend", when: "2 min ago", sats: 2_100 },
  { name: "Coffee", when: "1 h ago", sats: -4_500 },
  { name: "Podcast split", when: "3 h ago", sats: 840 },
  { name: "you@yourdomain.com", when: "Yesterday", sats: -21_000 },
  { name: "BOLT12 offer", when: "Yesterday", sats: 50_000 },
  { name: "Relay subscription", when: "Mon", sats: -1_000 },
  { name: "Top-up from Main", when: "Sun", sats: 100_000 },
];

const Icon = ({ d }: { d: string }) => (
  <svg className="ic" viewBox="0 0 24 24" fill="none" stroke="currentColor" strokeWidth="2" strokeLinecap="round" strokeLinejoin="round">
    <path d={d} />
  </svg>
);

/**
 * The Android app, drawn: its home screen (light) in front of its transactions (dark), as
 * on the website. Decoration only; `className` sets the size through its font-size.
 */
export function AppPhones({ className }: { className?: string }) {
  const btc = unitLabel() === "₿";
  return (
    <div className={`ap-phones ${className ?? ""}`} aria-hidden="true">
      <div className="ap-phone back">
        <div className="ap-screen">
          <div className="ap-sbar">
            <span>9:41</span>
            <i />
          </div>
          <div className="ap-appbar">
            <Icon d="M15 18l-6-6 6-6" />
            <h5>Transactions</h5>
          </div>
          <ul className="ap-txs">
            {TXS.map((t) => (
              <li key={t.name} className={t.sats > 0 ? "in" : undefined}>
                <span className="dot">{t.sats > 0 ? "↓" : "↑"}</span>
                <p>
                  {t.name}
                  <small>{t.when}</small>
                </p>
                <span className="amt">
                  {t.sats > 0 ? "+" : "−"}
                  {btc && "₿"}
                  {Math.abs(t.sats).toLocaleString("en-US")}
                </span>
              </li>
            ))}
          </ul>
        </div>
      </div>
      <div className="ap-phone front">
        <div className="ap-screen">
          <div className="ap-sbar">
            <span>9:41</span>
            <i />
          </div>
          <div className="ap-appbar">
            <svg width="26" height="26" viewBox="0 0 1024 1024">
              <defs>
                <radialGradient id="ap-logo" cx="65%" cy="12%" r="105%">
                  <stop offset="0" stopColor="#009F96" />
                  <stop offset=".55" stopColor="#007B76" />
                  <stop offset="1" stopColor="#004C49" />
                </radialGradient>
              </defs>
              <rect width="1024" height="1024" rx="285" fill="url(#ap-logo)" />
              <circle cx="512" cy="237" r="91" fill="#FF9C0A" />
              <path fill="#F7F6F0" fillRule="evenodd" d="M462 348H562L846 785H706L512 486L318 785H178Z" />
              <path fill="#F7F6F0" d="M450 645H574L581 785H443Z" />
            </svg>
            <span className="wm">allod</span>
            <span className="sp" />
            <Icon d="M3 12a9 9 0 1 0 3-6.7L3 8M3 3v5h5M12 7v5l3 2" />
          </div>
          <div className="ap-bal">
            <span className="ap-glow">
              <svg className="ap-ghost" viewBox="178 348 668 437">
                <path d="M462 348H562L846 785H706L512 486L318 785H178ZM450 645H574L581 785H443Z" />
              </svg>
              <b>{btc ? "₿184,210" : "184,210"}</b>
              {!btc && <small>{unitLabel()}</small>}
            </span>
            <em>you@yourdomain.com</em>
          </div>
          <div className="ap-btns">
            <span className="rx">↓ Receive</span>
            <span className="tx">↑ Send</span>
          </div>
        </div>
      </div>
    </div>
  );
}
