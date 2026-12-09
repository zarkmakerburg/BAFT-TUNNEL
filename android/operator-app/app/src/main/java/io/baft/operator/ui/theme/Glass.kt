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
import androidx.compose.ui.draw.blur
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

/**
 * The moving light behind the glass. Two soft colour fields drift very slowly, so the glass
 * surfaces above them have something to refract. The blur needs Android 12; on older versions the
 * gradients still paint, only without the softening.
 */
@Composable
fun LiquidBackdrop(modifier: Modifier = Modifier, content: @Composable BoxScope.() -> Unit) {
    val dark = LocalDarkTheme.current
    val sky = if (dark) {
        listOf(Color(0xFF04060D), Color(0xFF0A1024), Color(0xFF060A17))
    } else {
        listOf(Color(0xFFF9FAFF), Color(0xFFE7ECFF), Color(0xFFF3F9FF))
    }
    val drift = rememberInfiniteTransition(label = "liquid")
    val phase by drift.animateFloat(
        initialValue = 0f,
        targetValue = 1f,
        animationSpec = infiniteRepeatable(tween(26_000, easing = LinearEasing), RepeatMode.Restart),
        label = "phase",
    )
    Box(modifier.fillMaxSize().background(Brush.verticalGradient(sky))) {
        Canvas(Modifier.fillMaxSize().blur(80.dp)) {
            val w = size.width
            val h = size.height
            val angle = phase * 2f * PI.toFloat()
            val bloom = if (dark) 0.55f else 0.40f

            fun field(color: Color, x: Float, y: Float, radius: Float, alpha: Float) {
                val center = Offset(x * w, y * h)
                drawCircle(
                    brush = Brush.radialGradient(
                        colors = listOf(color.copy(alpha = alpha), Color.Transparent),
                        center = center,
                        radius = radius,
                    ),
                    radius = radius,
                    center = center,
                )
            }

            field(
                Palette.Violet,
                0.18f + 0.06f * sin(angle),
                0.16f + 0.04f * cos(angle),
                w * 0.85f,
                bloom,
            )
            field(
                Palette.Aqua,
                0.86f + 0.05f * cos(angle * 0.8f),
                0.34f + 0.05f * sin(angle * 0.7f),
                w * 0.75f,
                 bloom * 0.8f,
            )
            field(
                Palette.Rose,
                0.24f + 0.05f * cos(angle * 1.2f),
                0.92f + 0.04f * sin(angle * 0.9f),
                w * 0.7f,
                bloom * 0.55f,
            )
        }
        content()
    }
}

/** A translucent panel with a bright rim: the basic unit of the liquid glass look. */
@Composable
fun GlassCard(
    modifier: Modifier = Modifier,
    shape: Shape = RoundedCornerShape(28.dp),
    contentPadding: PaddingValues = PaddingValues(18.dp),
    content: @Composable ColumnScope.() -> Unit,
) {
    val dark = LocalDarkTheme.current
    val fill = if (dark) {
        Brush.linearGradient(listOf(Color.White.copy(alpha = 0.11f), Color.White.copy(alpha = 0.03f)))
    } else {
        Brush.linearGradient(listOf(Color.White.copy(alpha = 0.90f), Color.White.copy(alpha = 0.58f)))
    }
    val rim = if (dark) {
        Brush.linearGradient(listOf(Color.White.copy(alpha = 0.38f), Color.White.copy(alpha = 0.04f)))
    } else {
        Brush.linearGradient(listOf(Color.White, Color.White.copy(alpha = 0.55f)))
    }
    Column(
        modifier = modifier
            .shadow(
                elevation = 22.dp,
                shape = shape,
                clip = false,
                ambientColor = Color.Black.copy(alpha = if (dark) 0.30f else 0.12f),
                spotColor = Palette.Violet.copy(alpha = if (dark) 0.22f else 0.16f),
            )
            .clip(shape)
            .background(fill)
            .border(1.dp, rim, shape)
            .padding(contentPadding),
        verticalArrangement = Arrangement.spacedBy(10.dp),
        content = content,
    )
}

@Composable
fun GlassPrimaryButton(
    text: String,
    onClick: () -> Unit,
    modifier: Modifier = Modifier,
    enabled: Boolean = true,
) {
    val shape = RoundedCornerShape(20.dp)
    Box(
        modifier = modifier
            .height(54.dp)
            .shadow(
                elevation = 18.dp,
                shape = shape,
                clip = false,
                ambientColor = Palette.Violet.copy(alpha = if (enabled) 0.45f else 0.10f),
                spotColor = Palette.Aqua.copy(alpha = if (enabled) 0.40f else 0.10f),
            )
            .clip(shape)
            .background(
                if (enabled) {
                    Brush.horizontalGradient(listOf(Palette.Indigo, Palette.Violet, Palette.Aqua))
                } else {
                    Brush.horizontalGradient(listOf(Color.Gray.copy(alpha = 0.5f), Color.Gray.copy(alpha = 0.4f)))
                },
            )
            .border(1.dp, Color.White.copy(alpha = 0.30f), shape)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 22.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            color = Color.White,
            style = MaterialTheme.typography.titleMedium,
            fontWeight = FontWeight.SemiBold,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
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
    val dark = LocalDarkTheme.current
    val shape = RoundedCornerShape(18.dp)
    val fill = if (dark) Color.White.copy(alpha = 0.08f) else Color.White.copy(alpha = 0.62f)
    Box(
        modifier = modifier
            .height(46.dp)
            .clip(shape)
            .background(fill)
            .border(1.dp, accent.copy(alpha = if (dark) 0.45f else 0.35f), shape)
            .clickable(enabled = enabled, onClick = onClick)
            .padding(horizontal = 16.dp),
        contentAlignment = Alignment.Center,
    ) {
        Text(
            text = text,
            color = if (enabled) accent else accent.copy(alpha = 0.45f),
            style = MaterialTheme.typography.labelLarge,
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
    }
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
    val tint = if (dark) Color.White.copy(alpha = 0.30f) else Color.White.copy(alpha = 0.70f)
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
                checkedThumbColor = Color.White,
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
                targetValue = if (active) Color.White else MaterialTheme.colorScheme.onSurfaceVariant,
                label = "segmentText",
            )
            Box(
                modifier = Modifier
                    .weight(1f)
                    .height(38.dp)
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
                    maxLines = 1,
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
            maxLines = 1,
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
            maxLines = 1,
            overflow = TextOverflow.Ellipsis,
        )
        Text(
            text = value,
            style = MaterialTheme.typography.titleMedium,
            color = MaterialTheme.colorScheme.onSurface,
            maxLines = 1,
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
    Canvas(modifier.size(22.dp)) {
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
