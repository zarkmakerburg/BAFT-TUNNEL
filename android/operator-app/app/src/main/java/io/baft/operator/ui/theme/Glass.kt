package io.baft.operator.ui.theme

import androidx.compose.animation.animateColorAsState
import androidx.compose.animation.core.LinearEasing
import androidx.compose.animation.core.RepeatMode
import androidx.compose.animation.core.animateFloat
import androidx.compose.animation.core.infiniteRepeatable
import androidx.compose.animation.core.rememberInfiniteTransition
import androidx.compose.animation.core.tween
import androidx.compose.foundation.Canvas
import androidx.compose.foundation.background
import androidx.compose.foundation.border
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Box
import androidx.compose.foundation.layout.BoxScope
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.ColumnScope
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.layout.size
import androidx.compose.foundation.shape.RoundedCornerShape
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material3.LocalContentColor
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.OutlinedTextFieldDefaults
import androidx.compose.material3.Switch
import androidx.compose.material3.SwitchDefaults
import androidx.compose.material3.Text
import androidx.compose.runtime.Composable
import androidx.compose.runtime.getValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.foundation.layout.heightIn
import androidx.compose.ui.text.style.TextAlign
import androidx.compose.ui.draw.scale
import androidx.compose.ui.draw.clip
import androidx.compose.ui.draw.shadow
import androidx.compose.ui.geometry.CornerRadius
import androidx.compose.ui.geometry.Offset
import androidx.compose.ui.geometry.Rect
import androidx.compose.ui.geometry.Size
import androidx.compose.ui.graphics.Brush
import androidx.compose.ui.graphics.Color
import androidx.compose.ui.graphics.Path
import androidx.compose.ui.graphics.Shape
import androidx.compose.ui.graphics.StrokeCap
import androidx.compose.ui.graphics.drawscope.Stroke
import androidx.compose.ui.text.font.FontWeight
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.style.TextOverflow
import androidx.compose.ui.unit.Dp
import androidx.compose.ui.unit.dp
import kotlin.math.PI
import kotlin.math.cos
import kotlin.math.sin

@Composable
fun LiquidBackdrop(modifier: Modifier = Modifier, content: @Composable BoxScope.() -> Unit) {
    val colors = MaterialTheme.colorScheme
    val start = if (LocalDarkTheme.current) Color(0xFF30251E) else Color(0xFFF4E8D8)
    Box(modifier.fillMaxSize().background(Brush.linearGradient(listOf(start, colors.background,
        colors.background, start))), content = content)
}

@Composable
fun GlassCard(
    modifier: Modifier = Modifier,
    shape: Shape = RoundedCornerShape(22.dp),
    contentPadding: PaddingValues = PaddingValues(18.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    Column(modifier.clip(shape).background(MaterialTheme.colorScheme.surface)
        .border(1.dp, MaterialTheme.colorScheme.outlineVariant, shape).padding(contentPadding),
        verticalArrangement = Arrangement.spacedBy(12.dp), content = content)
}

@Composable
fun GlassPrimaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    disconnect: Boolean = false,
) {
    val colors = MaterialTheme.colorScheme
    val fill by animateColorAsState(if (disconnect) colors.tertiary else colors.primary, label = "action")
    androidx.compose.material3.Button(
        onClick = onClick, enabled = enabled, modifier = modifier.heightIn(min = 54.dp),
        shape = RoundedCornerShape(16.dp), contentPadding = PaddingValues(10.dp),
        colors = androidx.compose.material3.ButtonDefaults.buttonColors(
            containerColor = fill, contentColor = if (disconnect) colors.onTertiary else colors.onPrimary),
    ) {
        Text(text, style = MaterialTheme.typography.titleMedium, textAlign = TextAlign.Center)
    }
}

@Composable
fun GlassButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
    accent: Color = MaterialTheme.colorScheme.primary,
) {
    val colors = MaterialTheme.colorScheme
    androidx.compose.material3.OutlinedButton(
        onClick = onClick, enabled = enabled, modifier = modifier.heightIn(min = 48.dp),
        shape = RoundedCornerShape(15.dp), contentPadding = PaddingValues(8.dp),
        border = androidx.compose.foundation.BorderStroke(1.dp, colors.outlineVariant),
        colors = androidx.compose.material3.ButtonDefaults.outlinedButtonColors(
            contentColor = accent, containerColor = colors.surfaceVariant),
    ) { Text(text, style = MaterialTheme.typography.labelLarge, textAlign = TextAlign.Center) }
}

@Composable
fun GlassField(
    value: String,
    onValueChange: (String) -> Unit,
    label: String,
    modifier: Modifier = Modifier,
    singleLine: Boolean = true,
    visualTransformation: VisualTransformation = VisualTransformation.None,
    keyboardOptions: KeyboardOptions = KeyboardOptions.Default,
    helper: String? = null,
    isError: Boolean = false,
    trailing: (@Composable () -> Unit)? = null,
) {
    val dark = LocalDarkTheme.current
    val tint = MaterialTheme.colorScheme.surfaceVariant
    Column(modifier = modifier, verticalArrangement = Arrangement.spacedBy(4.dp)) {
        OutlinedTextField(
            value = value,
            onValueChange = onValueChange,
            label = { Text(label) },
            singleLine = singleLine,
            visualTransformation = visualTransformation,
            keyboardOptions = keyboardOptions,
            isError = isError,
            shape = RoundedCornerShape(18.dp),
            trailingIcon = trailing,
            modifier = Modifier.fillMaxWidth(),
            colors = OutlinedTextFieldDefaults.colors(
                focusedContainerColor = tint,
                unfocusedContainerColor = tint.copy(alpha = tint.alpha * 0.75f),
                focusedBorderColor = MaterialTheme.colorScheme.primary,
                unfocusedBorderColor = MaterialTheme.colorScheme.outline.copy(alpha = 0.55f),
                cursorColor = MaterialTheme.colorScheme.primary,
                errorBorderColor = MaterialTheme.colorScheme.error,
            ),
        )
        if (helper != null) {
            Text(
                text = helper,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
    }
}

@Composable
fun GlassSwitchRow(
    title: String,
    subtitle: String,
    checked: Boolean,
    onCheckedChange: (Boolean) -> Unit,
) {
    Row(
        modifier = Modifier.fillMaxWidth(),
        verticalAlignment = Alignment.CenterVertically,
        horizontalArrangement = Arrangement.spacedBy(12.dp),
    ) {
        Column(Modifier.weight(1f)) {
            Text(title, style = MaterialTheme.typography.titleSmall)
            Text(
                subtitle,
                style = MaterialTheme.typography.bodySmall,
                color = MaterialTheme.colorScheme.onSurfaceVariant,
            )
        }
        Switch(
            checked = checked,
            onCheckedChange = onCheckedChange,
            colors = SwitchDefaults.colors(
                checkedThumbColor = MaterialTheme.colorScheme.onPrimary,
                checkedTrackColor = MaterialTheme.colorScheme.primary,
            ),
        )
    }
}

/** Small segmented control inside a glass pill. */
@Composable
fun GlassSegmented(
    options: List<String>,
    selected: Int,
    onSelect: (Int) -> Unit,
    modifier: Modifier = Modifier,
) {
    val dark = LocalDarkTheme.current
    val shape = RoundedCornerShape(16.dp)
    Row(
        modifier = modifier
            .fillMaxWidth()
            .clip(shape)
            .background(if (dark) Color.White.copy(alpha = 0.06f) else Color.White.copy(alpha = 0.55f))
            .border(1.dp, Color.White.copy(alpha = if (dark) 0.16f else 0.75f), shape)
            .padding(4.dp),
        horizontalArrangement = Arrangement.spacedBy(4.dp),
    ) {
        options.forEachIndexed { index, option ->
            val active = index == selected
            val textColor by animateColorAsState(
                targetValue = if (active) MaterialTheme.colorScheme.onPrimary else MaterialTheme.colorScheme.onSurfaceVariant,
                label = "segmentText",
            )
            Box(
                modifier = Modifier
                    .weight(1f)
                    .heightIn(min = 48.dp)
                    .clip(RoundedCornerShape(12.dp))
                    .background(
                        if (active) {
                            Brush.horizontalGradient(listOf(Palette.Indigo, Palette.Violet))
                        } else {
                            Brush.horizontalGradient(listOf(Color.Transparent, Color.Transparent))
                        },
                    )
                    .clickable { onSelect(index) },
                contentAlignment = Alignment.Center,
            ) {
                Text(
                    text = option,
                    color = textColor,
                    style = MaterialTheme.typography.labelLarge,
                    maxLines = 3,
                    overflow = TextOverflow.Ellipsis,
                )
            }
        }
    }
}

@Composable
fun GlassPill(text: String, accent: Color = MaterialTheme.colorScheme.primary, modifier: Modifier = Modifier) {
    Box(
        modifier = modifier
            .clip(RoundedCornerShape(50))
            .background(accent.copy(alpha = 0.16f))
            .border(1.dp, accent.copy(alpha = 0.35f), RoundedCornerShape(50))
            .padding(horizontal = 12.dp, vertical = 5.dp),
    ) {
        Text(
            text = text,
            style = MaterialTheme.typography.labelMedium,
            color = accent,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

@Composable
fun StatTile(label: String, value: String, accent: Color, modifier: Modifier = Modifier) {
    val dark = LocalDarkTheme.current
    Column(
        modifier = modifier
            .clip(RoundedCornerShape(18.dp))
            .background(if (dark) Color.White.copy(alpha = 0.06f) else Color.White.copy(alpha = 0.55f))
            .border(1.dp, accent.copy(alpha = 0.22f), RoundedCornerShape(18.dp))
            .padding(horizontal = 14.dp, vertical = 12.dp),
        verticalArrangement = Arrangement.spacedBy(2.dp),
    ) {
        Text(
            text = label,
            style = MaterialTheme.typography.labelSmall,
            color = MaterialTheme.colorScheme.onSurfaceVariant,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = value,
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 3,
            overflow = TextOverflow.Ellipsis,
        )
    }
}

/** Glyphs are drawn here, so the app needs no icon dependency and the strokes match the glass rim. */
enum class Glyph {
    Home,
    Server,
    Terminal,
    Logs,
    Settings,
    Lock,
    Shield,
    Sun,
    Moon,
    Globe,
    Plus,
    Trash,
    Check,
    Back,
    Power,
    Refresh,
}

@Composable
fun GlyphIcon(
    glyph: Glyph,
    modifier: Modifier = Modifier,
    tint: Color = LocalContentColor.current,
    stroke: Dp = 1.7.dp,
) {
    val rtl = androidx.compose.ui.platform.LocalLayoutDirection.current == androidx.compose.ui.unit.LayoutDirection.Rtl
    Canvas(modifier.size(22.dp).scale(if (rtl && glyph == Glyph.Back) -1f else 1f, 1f)) {
        val s = size.minDimension
        val w = stroke.toPx()
        fun at(x: Float, y: Float) = Offset(x * s, y * s)
        fun line(x1: Float, y1: Float, x2: Float, y2: Float) =
            drawLine(tint, at(x1, y1), at(x2, y2), strokeWidth = w, cap = StrokeCap.Round)
        fun outline(x: Float, y: Float, width: Float, height: Float, radius: Float) =
            drawRoundRect(
                color = tint,
                topLeft = at(x, y),
                size = Size(width * s, height * s),
                cornerRadius = CornerRadius(radius * s),
                style = Stroke(w),
            )
        fun circle(x: Float, y: Float, radius: Float, filled: Boolean = false) =
            drawCircle(tint, radius = radius * s, center = at(x, y), style = if (filled) androidx.compose.ui.graphics.drawscope.Fill else Stroke(w))

        when (glyph) {
            Glyph.Home -> {
                line(0.14f, 0.50f, 0.50f, 0.18f)
                line(0.50f, 0.18f, 0.86f, 0.50f)
                line(0.22f, 0.48f, 0.22f, 0.84f)
                line(0.22f, 0.84f, 0.78f, 0.84f)
                line(0.78f, 0.84f, 0.78f, 0.48f)
                line(0.42f, 0.84f, 0.42f, 0.62f)
                line(0.42f, 0.62f, 0.58f, 0.62f)
                line(0.58f, 0.62f, 0.58f, 0.84f)
            }
            Glyph.Server -> {
                outline(0.16f, 0.16f, 0.68f, 0.28f, 0.08f)
                outline(0.16f, 0.56f, 0.68f, 0.28f, 0.08f)
                circle(0.28f, 0.30f, 0.035f, filled = true)
                circle(0.28f, 0.70f, 0.035f, filled = true)
                line(0.42f, 0.30f, 0.72f, 0.30f)
                line(0.42f, 0.70f, 0.72f, 0.70f)
            }
            Glyph.Terminal -> {
                outline(0.10f, 0.18f, 0.80f, 0.64f, 0.14f)
                line(0.28f, 0.38f, 0.40f, 0.50f)
                line(0.40f, 0.50f, 0.28f, 0.62f)
                line(0.48f, 0.62f, 0.68f, 0.62f)
            }
            Glyph.Logs -> {
                line(0.18f, 0.26f, 0.82f, 0.26f)
                line(0.18f, 0.50f, 0.72f, 0.50f)
                line(0.18f, 0.74f, 0.58f, 0.74f)
            }
            Glyph.Settings -> {
                line(0.16f, 0.28f, 0.84f, 0.28f)
                line(0.16f, 0.50f, 0.84f, 0.50f)
                line(0.16f, 0.72f, 0.84f, 0.72f)
                circle(0.36f, 0.28f, 0.075f)
                circle(0.64f, 0.50f, 0.075f)
                circle(0.44f, 0.72f, 0.075f)
            }
            Glyph.Lock -> {
                outline(0.22f, 0.44f, 0.56f, 0.42f, 0.10f)
                drawArc(
                    color = tint,
                    startAngle = 180f,
                    sweepAngle = 180f,
                    useCenter = false,
                    topLeft = at(0.32f, 0.16f),
                    size = Size(0.36f * s, 0.36f * s),
                    style = Stroke(w),
                )
                circle(0.50f, 0.65f, 0.05f, filled = true)
            }
            Glyph.Shield -> {
                val path = Path().apply {
                    moveTo(0.50f * s, 0.14f * s)
                    lineTo(0.84f * s, 0.28f * s)
                    lineTo(0.84f * s, 0.52f * s)
                    quadraticTo(0.84f * s, 0.76f * s, 0.50f * s, 0.88f * s)
                    quadraticTo(0.16f * s, 0.76f * s, 0.16f * s, 0.52f * s)
                    lineTo(0.16f * s, 0.28f * s)
                    close()
                }
                drawPath(path, tint, style = Stroke(w))
            }
            Glyph.Sun -> {
                circle(0.50f, 0.50f, 0.16f)
                for (i in 0 until 8) {
                    val a = i * PI.toFloat() / 4f
                    val from = 0.30f
                    val to = 0.42f
                    line(
                        0.50f + from * cos(a),
                        0.50f + from * sin(a),
                        0.50f + to * cos(a),
                        0.50f + to * sin(a),
                    )
                }
            }
            Glyph.Moon -> {
                val path = Path().apply {
                    moveTo(0.64f * s, 0.14f * s)
                    quadraticTo(0.18f * s, 0.26f * s, 0.28f * s, 0.60f * s)
                    quadraticTo(0.36f * s, 0.86f * s, 0.68f * s, 0.88f * s)
                    quadraticTo(0.40f * s, 0.74f * s, 0.42f * s, 0.50f * s)
                    quadraticTo(0.44f * s, 0.26f * s, 0.64f * s, 0.14f * s)
                    close()
                }
                drawPath(path, tint, style = Stroke(w))
            }
            Glyph.Globe -> {
                circle(0.50f, 0.50f, 0.32f)
                drawOval(
                    color = tint,
                    topLeft = at(0.32f, 0.18f),
                    size = Size(0.36f * s, 0.64f * s),
                    style = Stroke(w),
                )
                line(0.18f, 0.50f, 0.82f, 0.50f)
            }
            Glyph.Plus -> {
                line(0.50f, 0.20f, 0.50f, 0.80f)
                line(0.20f, 0.50f, 0.80f, 0.50f)
            }
            Glyph.Trash -> {
                line(0.20f, 0.30f, 0.80f, 0.30f)
                line(0.40f, 0.18f, 0.60f, 0.18f)
                line(0.28f, 0.30f, 0.34f, 0.84f)
                line(0.72f, 0.30f, 0.66f, 0.84f)
                line(0.34f, 0.84f, 0.66f, 0.84f)
            }
            Glyph.Check -> {
                line(0.22f, 0.52f, 0.42f, 0.72f)
                line(0.42f, 0.72f, 0.78f, 0.30f)
            }
            Glyph.Back -> {
                line(0.62f, 0.20f, 0.32f, 0.50f)
                line(0.32f, 0.50f, 0.62f, 0.80f)
            }
            Glyph.Power -> {
                drawArc(
                    color = tint,
                    startAngle = -60f,
                    sweepAngle = 300f,
                    useCenter = false,
                    topLeft = at(0.16f, 0.24f),
                    size = Size(0.68f * s, 0.68f * s),
                    style = Stroke(w),
                )
                line(0.50f, 0.12f, 0.50f, 0.46f)
            }
            Glyph.Refresh -> {
                drawArc(
                    color = tint,
                    startAngle = -40f,
                    sweepAngle = 280f,
                    useCenter = false,
                    topLeft = at(0.18f, 0.20f),
                    size = Size(0.64f * s, 0.64f * s),
                    style = Stroke(w),
                )
                line(0.72f, 0.18f, 0.82f, 0.42f)
                line(0.82f, 0.42f, 0.58f, 0.40f)
            }
        }
    }
}
