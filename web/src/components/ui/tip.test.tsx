import { cleanup, fireEvent, render, screen } from "@testing-library/react";
import { afterEach, describe, expect, it } from "vitest";
import { Tip } from "./tip";

afterEach(cleanup);

describe("Tip", () => {
  it("keeps its text off the page until hovered, focused or tapped", () => {
    render(<Tip label="About fees">Fees are paid per payment.</Tip>);
    const trigger = screen.getByRole("button", { name: "About fees" });
    const tip = document.getElementById(trigger.getAttribute("aria-describedby")!)!;
    // Hidden, but still the trigger's description for screen readers.
    expect(tip.hidden).toBe(true);
    expect(tip.textContent).toBe("Fees are paid per payment.");
    fireEvent.mouseEnter(trigger);
    expect(tip.hidden).toBe(false);
    fireEvent.mouseLeave(trigger);
    expect(tip.hidden).toBe(true);
    // A tap keeps it open until Escape or a tap elsewhere.
    fireEvent.click(trigger);
    expect(tip.hidden).toBe(false);
    fireEvent.keyDown(document, { key: "Escape" });
    expect(tip.hidden).toBe(true);
    fireEvent.keyDown(trigger, { key: "Enter" });
    expect(tip.hidden).toBe(false);
    fireEvent.pointerDown(document.body);
    fireEvent.blur(trigger);
    expect(tip.hidden).toBe(true);
  });
});
