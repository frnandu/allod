package net.allod.wallet.ui

import androidx.compose.ui.graphics.Color
import kotlin.math.abs
import kotlin.test.Test
import kotlin.test.assertEquals
import kotlin.test.assertTrue

class ParticlesTest {
    /** A white bar with a grey one next to it, as an amount and its unit. */
    private fun bars(width: Int, height: Int, density: Float) = Particles.of(width, height, density) { x, y ->
        when {
            y < height / 4 -> Color.Transparent
            x < width / 2 -> Color.White
            else -> Color.Gray
        }
    }

    @Test
    fun allLeaveOverTheTopEdge() {
        val p = bars(200, 80, 2f)
        assertTrue(p.count > 1000)
        p.inFlight(0f, top = 500f) { i, _, _, _ -> error("$i has left already") }
        var ended = 0
        // The edge is 500 px above the amount.
        p.inFlight(1f, top = 500f) { i, _, y, _ ->
            assertTrue(y < -500f, "$i ends at $y")
            ended++
        }
        assertEquals(p.count, ended)
    }

    @Test
    fun wearsAwayFromTheTopDown() {
        val p = bars(200, 80, 2f)
        var before = p.wearing(0f)
        assertTrue(before.second <= 22f, "whole at first: $before")
        for (gone in listOf(0.2f, 0.4f, 0.6f)) {
            val now = p.wearing(gone)
            assertTrue(now.first > before.first && now.second > before.second && now.first < now.second)
            before = now
        }
        assertTrue(p.wearing(0.63f).first >= 78f, "nothing left of it before the end")
    }

    @Test
    fun movesWithoutJumps() {
        val p = bars(200, 80, 2f)
        val before = arrayOfNulls<Float>(p.count)
        // 60 frames a second.
        for (frame in 1..192) p.inFlight(frame / 192f, 500f) { i, x, y, _ ->
            val last = before[i]
            if (last == null) assertTrue(x in -5f..205f && y in -5f..80f, "$i starts at $x,$y")
            else assertTrue(abs(y - last) < 40, "$i jumped from $last to $y in frame $frame")
            before[i] = y
        }
    }

    @Test
    fun waitingFillsFromTheBottomButNeverHalf() {
        val p = bars(200, 80, 2f)
        assertEquals(0f, filledAfter(0f))
        var before = p.front(0f)
        assertTrue(before > 78f, "nothing filled at first: $before")
        for (seconds in listOf(5, 10, 30, 3600)) {
            val part = filledAfter(seconds * 1000f)
            assertTrue(part < 0.5f)
            val front = p.front(part)
            assertTrue(front <= before && front > 40f, "filled down from $front after $seconds s")
            before = front
            // Grains land right above what is filled.
            repeat(50) { assertTrue(p.rowOf(p.landing(front)) in front - 12f..front) }
        }
    }

    @Test
    fun onlyTheRestArrivesOnceItIsPaid() {
        val p = bars(200, 80, 2f)
        val filled = p.front(0.3f)
        var coming = 0
        p.inFlight(1f, top = 500f, filled = filled) { i, _, _, _ ->
            assertTrue(p.rowOf(i) < filled)
            coming++
        }
        assertEquals(0.7f, coming.toFloat() / p.count, 0.05f)
        // What is filled stays so from the first moment on.
        for (gone in listOf(1f, 0.8f, 0.5f, 0.2f)) assertTrue(p.wearing(gone, filled).first <= filled)
    }

    @Test
    fun settlingSpeedsUpFromTheWaitingSpeedWithoutAJump() {
        assertEquals(0f, settledAfter(0f))
        assertEquals(1f, settledAfter(SETTLE_MS.toFloat()), 0.001f)
        // In falls per frame, as while waiting.
        val frame = 1000f / 60
        fun speed(ms: Float) = (settledAfter(ms + frame) - settledAfter(ms)) / Particles.FLIGHT
        val waiting = frame / FALL_MS
        assertEquals(waiting, speed(0f), waiting * 0.02f)
        var before = waiting
        var ms = frame
        while (ms < SETTLE_MS - 2 * frame) {
            val now = speed(ms)
            assertTrue(now > before - waiting * 0.02f, "slower at $ms ms")
            assertTrue(now - before < waiting * 0.06f, "from ${before / waiting} to ${now / waiting} times the waiting speed at $ms ms")
            before = now
            ms += frame
        }
        assertTrue(before > 3 * waiting)
    }

    @Test
    fun aBigAmountStaysCheapToDraw() {
        assertTrue(bars(1400, 260, 3.5f).count in 1000..4500)
    }

    @Test
    fun nothingVisibleIsNoParticles() {
        val p = Particles.of(10, 10, 1f) { _, _ -> Color.Transparent }
        assertEquals(0, p.count)
    }
}
