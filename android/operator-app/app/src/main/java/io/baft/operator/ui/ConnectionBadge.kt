package io.baft.operator.ui

import androidx.compose.animation.core.*
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.layout.size
import androidx.compose.material3.MaterialTheme
import androidx.compose.runtime.*
import androidx.compose.ui.Modifier
import androidx.compose.ui.geometry.*
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.unit.dp
import kotlin.math.*

/** Only a live SSH session closes the shackle. The spinner is indeterminate. */
@Composable
internal fun ConnectionBadge(phase: ConnectionState.Phase) {
    val live = phase == ConnectionState.Phase.CONNECTED
    val busy = phase == ConnectionState.Phase.CONNECTING
    val progress by animateFloatAsState(if (live) 1f else 0f, tween(480), label = "lock")
    val spin = if (busy) {
        rememberInfiniteTransition(label = "waiting").animateFloat(
            initialValue = 0f, targetValue = 360f,
            animationSpec = infiniteRepeatable(tween(1100, easing = LinearEasing)), label = "ring")
    } else null
    val colors = MaterialTheme.colorScheme
    val accent = if (phase == ConnectionState.Phase.FAILED) colors.error else colors.primary
    val cutout = if (phase == ConnectionState.Phase.FAILED) colors.onError else colors.onPrimary
    Canvas(Modifier.size(154.dp)) {
        val r = size.minDimension / 2
        val angle = spin?.value ?: 0f
        fun p(x: Float, y: Float) = center + Offset(r*x, r*y)
        repeat(60) { i ->
            val theta = (i*6 - 90) * PI / 180
            drawCircle(if (i < progress*60) accent else colors.outlineVariant, r*.017f,
                p(.96f*cos(theta).toFloat(), .96f*sin(theta).toFloat()))
        }
        drawCircle(colors.background.copy(alpha = .46f), .85f*r)
        drawCircle(colors.outlineVariant, .85f*r, style = Stroke(r*.014f))
        drawArc(accent, angle-90f, if (busy) 104f else 360f*progress, false,
            p(-.85f,-.85f), Size(1.7f*r,1.7f*r), style = Stroke(r*.05f, cap = StrokeCap.Round))
        val y = -.45f + .15f*progress
        drawArc(accent, 180f, 180f, false, p(-.2f,y-.2f), Size(.4f*r,.4f*r), style = Stroke(.08f*r))
        drawLine(accent, p(-.2f,y), p(-.2f,-.14f), .08f*r)
        drawLine(accent, p(.2f,y), p(.2f,y+.15f), .08f*r)
        drawRoundRect(accent, p(-.39f,-.19f), Size(.78f*r,.6f*r), CornerRadius(.12f*r))
        if (live) {
            drawLine(cutout, p(-.16f,.1f), p(-.04f,.22f), .065f*r, StrokeCap.Round)
            drawLine(cutout, p(-.04f,.22f), p(.18f,.00f), .065f*r, StrokeCap.Round)
        } else {
            drawCircle(cutout,.074f*r,p(0f,.07f))
            drawLine(cutout,p(0f,.07f),p(0f,.22f),.067f*r,StrokeCap.Round)
        }
    }
}
