import React from "react";

export const W = 300;
export const H = 620;
export const DEPTH = 22;

/** A phone in CSS 3D: a screen face, a back and stacked layers for its edge. */
export const Phone = ({ rotY, rotX, rotZ = 0, x, y, scale, children }: {
  rotY: number; rotX: number; rotZ?: number; x: number; y: number; scale: number; children: React.ReactNode;
}) => {
  const layers = Array.from({ length: DEPTH }, (_, i) => i);
  return (
    <div style={{ position: "absolute", left: 640 + x - W / 2, top: 360 + y - H / 2, width: W, height: H, perspective: 1800 }}>
      <div style={{
        position: "absolute", inset: 0, transformStyle: "preserve-3d",
        transform: `scale(${scale}) rotateX(${rotX}deg) rotateY(${rotY}deg) rotateZ(${rotZ}deg)`,
      }}>
        {layers.map((i) => (
          <div key={i} style={{
            position: "absolute", inset: 0, borderRadius: 44, background: i % 2 ? "#23292e" : "#2c343a",
            transform: `translateZ(${-i}px)`,
          }} />
        ))}
        <div style={{ position: "absolute", inset: 0, borderRadius: 44, background: "#0a0d0f", transform: `translateZ(${-DEPTH}px)`, boxShadow: "0 40px 90px rgba(0,0,0,.55)" }} />
        <div style={{
          position: "absolute", inset: 0, borderRadius: 44, background: "#101417",
          border: "3px solid #3a444b", boxSizing: "border-box", padding: 10, transform: "translateZ(1px)",
        }}>
          <div style={{ position: "relative", width: "100%", height: "100%", borderRadius: 34, overflow: "hidden", background: "#0e1214" }}>
            {children}
            <div style={{ position: "absolute", top: 10, left: "50%", marginLeft: -9, width: 18, height: 18, borderRadius: 9, background: "#000" }} />
          </div>
        </div>
        <div style={{
          position: "absolute", inset: 0, borderRadius: 44, pointerEvents: "none", transform: "translateZ(2px)",
          background: "linear-gradient(115deg, rgba(255,255,255,.10) 0%, rgba(255,255,255,0) 35%)",
        }} />
      </div>
    </div>
  );
};
