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
    fun payingEmptiesFromTheTopButNeverHalf() {
        val p = bars(200, 80, 2f)
        assertEquals(0f, emptiedAfter(0f))
        var before = p.emptied(0f)
        assertTrue(before < 22f, "whole at first: $before")
        for (seconds in listOf(2, 5, 10, 30, 3600)) {
            val part = emptiedAfter(seconds * 1000f)
            assertTrue(part < 0.5f)
            val row = p.emptied(part)
            assertTrue(row >= before && row < 52f, "emptied down to $row after $seconds s")
            before = row
            // Grains rise from right below what is empty.
            repeat(50) { assertTrue(p.rowOf(p.leaving(row)) in row..row + 12f) }
        }
        assertTrue(before > 35f, "hardly emptied: $before")
    }

    @Test
    fun onlyTheRestLeavesOnceItIsPaid() {
        val p = bars(200, 80, 2f)
        val emptied = p.emptied(0.3f)
        p.inFlight(0f, top = 500f, emptied = emptied) { i, _, _, _ -> error("$i has left already") }
        var leaving = 0
        p.inFlight(1f, top = 500f, emptied = emptied) { i, _, y, _ ->
            assertTrue(p.rowOf(i) >= emptied && y < -500f)
            leaving++
        }
        assertEquals(0.7f, leaving.toFloat() / p.count, 0.05f)
        // It goes on from the row that paying got to.
        assertEquals(emptied, p.wearing(0f, emptied = emptied).second, 0.01f)
        assertTrue(p.wearing(0.63f, emptied = emptied).first >= 78f, "nothing left of it before the end")
    }

    @Test
    fun whatIsLeftMeltsToTheGround() {
        val p = bars(200, 80, 2f)
        val edge = p.emptied(0.3f)
        var melting = 0
        p.melting(0f, edge) { i, x, y, _ ->
            assertTrue(p.rowOf(i) >= edge)
            assertEquals(p.rowOf(i), y, "$i has moved already")
            assertTrue(x in 0f..200f)
            melting++
        }
        assertEquals(0.7f, melting.toFloat() / p.count, 0.05f)
        val before = FloatArray(p.count)
        // 60 frames a second.
        val frames = MELT_MS * 60 / 1000
        for (frame in 0..frames) p.melting(frame / frames.toFloat(), edge) { i, _, y, _ ->
            if (frame > 0) assertTrue(y >= before[i] - 0.6f && y - before[i] < 12, "$i went from ${before[i]} to $y in frame $frame")
            before[i] = y
        }
        // In a puddle below the digits, dried up.
        p.melting(1f, edge) { _, _, y, opacity ->
            assertTrue(y in 90f..115f, "ends at $y")
            assertEquals(0f, opacity, 0.001f)
        }
    }

    @Test
    fun settlingSpeedsUpFromTheWaitingSpeedWithoutAJump() = speedsUp(FALL_MS, SETTLE_MS.toFloat(), 3f)

    @Test
    fun leavingSpeedsUpFromThePayingSpeedWithoutAJump() = speedsUp(RISE_MS.toFloat(), FLIGHT_MS.toFloat(), 1.9f)

    private fun speedsUp(oneWay: Float, total: Float, atLeast: Float) {
        assertEquals(0f, settledAfter(0f, oneWay, total))
        assertEquals(1f, settledAfter(total, oneWay, total), 0.001f)
        // In grains' ways per frame, as before it settled.
        val frame = 1000f / 60
        fun speed(ms: Float) = (settledAfter(ms + frame, oneWay, total) - settledAfter(ms, oneWay, total)) / Particles.FLIGHT
        val waiting = frame / oneWay
        assertEquals(waiting, speed(0f), waiting * 0.02f)
        var before = waiting
        var ms = frame
        while (ms < total - 2 * frame) {
            val now = speed(ms)
            assertTrue(now > before - waiting * 0.02f, "slower at $ms ms")
            assertTrue(now - before < waiting * 0.06f, "from ${before / waiting} to ${now / waiting} times the waiting speed at $ms ms")
            before = now
            ms += frame
        }
        assertTrue(before > atLeast * waiting)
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
