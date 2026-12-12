package solutions.sultanov.trc

import android.Manifest
import android.content.pm.PackageManager
import android.util.Size
import androidx.activity.compose.BackHandler
import androidx.activity.compose.rememberLauncherForActivityResult
import androidx.activity.result.contract.ActivityResultContracts
import androidx.camera.core.CameraSelector
import androidx.camera.core.FocusMeteringAction
import androidx.camera.core.ImageAnalysis
import androidx.camera.core.Preview
import androidx.camera.core.resolutionselector.ResolutionSelector
import androidx.camera.core.resolutionselector.ResolutionStrategy
import androidx.camera.lifecycle.ProcessCameraProvider
import androidx.camera.view.PreviewView
import androidx.compose.foundation.clickable
import androidx.compose.foundation.layout.Arrangement
import androidx.compose.foundation.layout.Column
import androidx.compose.foundation.layout.PaddingValues
import androidx.compose.foundation.layout.Row
import androidx.compose.foundation.layout.fillMaxSize
import androidx.compose.foundation.layout.fillMaxWidth
import androidx.compose.foundation.layout.height
import androidx.compose.foundation.layout.padding
import androidx.compose.foundation.lazy.LazyColumn
import androidx.compose.foundation.lazy.items
import androidx.compose.foundation.text.KeyboardOptions
import androidx.compose.material.icons.Icons
import androidx.compose.material.icons.automirrored.filled.ArrowBack
import androidx.compose.material3.Button
import androidx.compose.material3.Checkbox
import androidx.compose.material3.CircularProgressIndicator
import androidx.compose.material3.ExperimentalMaterial3Api
import androidx.compose.material3.HorizontalDivider
import androidx.compose.material3.Icon
import androidx.compose.material3.IconButton
import androidx.compose.material3.MaterialTheme
import androidx.compose.material3.OutlinedButton
import androidx.compose.material3.OutlinedTextField
import androidx.compose.material3.Scaffold
import androidx.compose.material3.Text
import androidx.compose.material3.TopAppBar
import androidx.compose.runtime.Composable
import androidx.compose.runtime.DisposableEffect
import androidx.compose.runtime.collectAsState
import androidx.compose.runtime.getValue
import androidx.compose.runtime.mutableStateOf
import androidx.compose.runtime.remember
import androidx.compose.runtime.saveable.rememberSaveable
import androidx.compose.runtime.setValue
import androidx.compose.ui.Alignment
import androidx.compose.ui.Modifier
import androidx.compose.ui.platform.LocalContext
import androidx.compose.ui.platform.LocalLifecycleOwner
import androidx.compose.ui.res.stringResource
import androidx.compose.ui.text.AnnotatedString
import androidx.compose.ui.text.font.FontFamily
import androidx.compose.ui.text.input.KeyboardCapitalization
import androidx.compose.ui.text.input.KeyboardType
import androidx.compose.ui.text.input.OffsetMapping
import androidx.compose.ui.text.input.TransformedText
import androidx.compose.ui.text.input.VisualTransformation
import androidx.compose.ui.text.TextStyle
import androidx.compose.ui.unit.dp
import androidx.compose.ui.unit.sp
import androidx.compose.ui.viewinterop.AndroidView
import androidx.core.content.ContextCompat
import com.google.zxing.BarcodeFormat
import com.google.zxing.BinaryBitmap
import com.google.zxing.DecodeHintType
import com.google.zxing.PlanarYUVLuminanceSource
import com.google.zxing.common.GlobalHistogramBinarizer
import com.google.zxing.common.HybridBinarizer
import com.google.zxing.qrcode.QRCodeReader
import java.util.concurrent.Executors
import java.util.concurrent.TimeUnit

/** Импорт настроек с компьютера: QR (камера или файл) -> код -> предпросмотр -> импорт. Пока не нажат «Импорт», ничего не сохраняется. */
@OptIn(ExperimentalMaterial3Api::class)
@Composable
fun ImportScreen(vm: MainViewModel, onBack: () -> Unit, onDone: () -> Unit) {
    val p by vm.pair.collectAsState()
    // шаг назад: из предпросмотра и ввода кода - к выбору источника, оттуда - выход
    val back = { if (p.text != null || p.plan != null) vm.pairReset() else onBack() }
    BackHandler(onBack = back)
    Scaffold(topBar = {
        TopAppBar(title = { Text(stringResource(R.string.import_computer)) }, navigationIcon = { IconButton(back) { Icon(Icons.AutoMirrored.Filled.ArrowBack, stringResource(R.string.back)) } })
    }) { pad ->
        val m = Modifier.padding(pad).fillMaxSize()
        when {
            p.plan != null -> PreviewStep(vm, p.plan!!, onDone, m)
            p.text != null -> CodeStep(vm, p, m)
            else -> SourceStep(vm, p.error, m)
        }
    }
}

@Composable
private fun SourceStep(vm: MainViewModel, error: String?, modifier: Modifier) {
    val ctx = LocalContext.current
    var scanning by rememberSaveable { mutableStateOf(false) }
    var denied by rememberSaveable { mutableStateOf(false) }
    val permission = rememberLauncherForActivityResult(ActivityResultContracts.RequestPermission()) { ok -> scanning = ok; denied = !ok }
    val pickFile = rememberLauncherForActivityResult(ActivityResultContracts.OpenDocument()) { u -> u?.let { vm.pairFile(it) } }
    if (scanning && ctx.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) {
        Column(modifier) {
            QrScanner(Modifier.weight(1f).fillMaxWidth()) { vm.pairText(it) }
            Text(stringResource(R.string.pair_scan_hint), Modifier.padding(16.dp))
            OutlinedButton({ scanning = false }, Modifier.padding(horizontal = 16.dp)) { Text(stringResource(R.string.cancel)) }
        }
        return
    }
    Column(modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.pair_intro))
        // объяснение до запроса разрешения; отказ не мешает импорту из файла
        Text(stringResource(R.string.pair_camera_why), style = MaterialTheme.typography.bodySmall)
        error?.let { Text(it, color = MaterialTheme.colorScheme.error) }
        if (denied) Text(stringResource(R.string.pair_camera_denied), color = MaterialTheme.colorScheme.error)
        Button({
            if (ctx.checkSelfPermission(Manifest.permission.CAMERA) == PackageManager.PERMISSION_GRANTED) scanning = true else permission.launch(Manifest.permission.CAMERA)
        }) { Text(stringResource(R.string.pair_scan)) }
        OutlinedButton({ pickFile.launch(arrayOf("*/*")) }) { Text(stringResource(R.string.pair_from_file)) }
    }
}

/** Камера (CameraX) + декодер zxing; сервисы Google не нужны. Каждое найденное `TRC1:` отдаётся наверх, остальные QR пропускаются. */
@Composable
private fun QrScanner(modifier: Modifier, onText: (String) -> Unit) {
    val ctx = LocalContext.current
    val owner = LocalLifecycleOwner.current
    val executor = remember { Executors.newSingleThreadExecutor() }
    val reader = remember { QRCodeReader() }
    val hints = remember { mapOf(DecodeHintType.POSSIBLE_FORMATS to listOf(BarcodeFormat.QR_CODE), DecodeHintType.TRY_HARDER to true) }
    DisposableEffect(Unit) { onDispose { executor.shutdown() } }
    AndroidView({ c ->
        PreviewView(c).also { view ->
            val future = ProcessCameraProvider.getInstance(c)
            future.addListener({
                val provider = future.get()
                val preview = Preview.Builder().build().also { it.surfaceProvider = view.surfaceProvider }
                // плотный QR (до ~2300 знаков) с экрана монитора: нужен самый большой кадр, какой даст камера
                val analysis = ImageAnalysis.Builder()
                    .setResolutionSelector(ResolutionSelector.Builder().setResolutionStrategy(ResolutionStrategy(Size(3840, 2160), ResolutionStrategy.FALLBACK_RULE_CLOSEST_LOWER_THEN_HIGHER)).build())
                    .setBackpressureStrategy(ImageAnalysis.STRATEGY_KEEP_ONLY_LATEST)
                    .build()
                analysis.setAnalyzer(executor) { img ->
                    try {
                        val plane = img.planes[0]
                        val buf = plane.buffer
                        val data = ByteArray(buf.remaining()).also { buf.get(it) }
                        // яркость кадра как есть; строка может быть шире кадра (rowStride)
                        val src = PlanarYUVLuminanceSource(data, plane.rowStride, img.height, 0, 0, img.width, img.height, false)
                        // муар монитора по-разному мешает двум способам перевода в чёрно-белое: пробуем оба
                        val text = try {
                            reader.decode(BinaryBitmap(HybridBinarizer(src)), hints).text
                        } catch (e: Exception) {
                            reader.reset()
                            reader.decode(BinaryBitmap(GlobalHistogramBinarizer(src)), hints).text
                        }
                        if (text.startsWith(PAIR_PREFIX)) view.post { onText(text) }
                    } catch (e: Exception) {
                        // в кадре нет читаемого QR: ждём следующий
                    } finally {
                        reader.reset()
                        img.close()
                    }
                }
                provider.unbindAll()
                val camera = provider.bindToLifecycle(owner, CameraSelector.DEFAULT_BACK_CAMERA, preview, analysis)
                // вплотную к монитору камера не фокусируется: приближение x2 даёт держать телефон дальше,
                // а фокус - по центру кадра, где QR; касание экрана - перефокусировать
                camera.cameraControl.setZoomRatio(2f)
                val focus = {
                    val point = view.meteringPointFactory.createPoint(view.width / 2f, view.height / 2f)
                    camera.cameraControl.startFocusAndMetering(FocusMeteringAction.Builder(point).setAutoCancelDuration(2, TimeUnit.SECONDS).build())
                }
                view.post { focus() }
                view.setOnClickListener { focus() }
            }, ContextCompat.getMainExecutor(c))
        }
    }, modifier)
}

/** Код `XXXX-XXXX`: в состоянии 8 знаков без дефиса, дефис рисуется. */
private object DashedCode : VisualTransformation {
    override fun filter(text: AnnotatedString): TransformedText {
        val out = if (text.length > 4) text.substring(0, 4) + "-" + text.substring(4) else text.text
        return TransformedText(AnnotatedString(out), object : OffsetMapping {
            override fun originalToTransformed(offset: Int) = if (offset <= 4) offset else offset + 1
            override fun transformedToOriginal(offset: Int) = if (offset <= 4) offset else offset - 1
        })
    }
}

@Composable
private fun CodeStep(vm: MainViewModel, p: PairState, modifier: Modifier) {
    var code by rememberSaveable { mutableStateOf("") }
    val locked = p.wrong >= PAIR_MAX_TRIES
    Column(modifier.padding(16.dp), verticalArrangement = Arrangement.spacedBy(12.dp)) {
        Text(stringResource(R.string.pair_code_prompt))
        if (locked) {
            Text(stringResource(R.string.pair_locked), color = MaterialTheme.colorScheme.error)
            Button({ vm.pairReset() }) { Text(stringResource(R.string.back)) }
            return@Column
        }
        OutlinedTextField(
            code, { v -> code = v.filter { it.isLetterOrDigit() }.uppercase().take(8) },
            Modifier.fillMaxWidth(), singleLine = true, enabled = !p.busy, visualTransformation = DashedCode,
            textStyle = TextStyle(fontFamily = FontFamily.Monospace, fontSize = 24.sp),
            keyboardOptions = KeyboardOptions(capitalization = KeyboardCapitalization.Characters, autoCorrectEnabled = false, keyboardType = KeyboardType.Ascii),
        )
        p.error?.let { Text(it + if (p.wrong > 0) " (${p.wrong}/$PAIR_MAX_TRIES)" else "", color = MaterialTheme.colorScheme.error) }
        if (p.busy) {
            Row(verticalAlignment = Alignment.CenterVertically, horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                CircularProgressIndicator(Modifier.height(24.dp))
                Text(stringResource(R.string.pair_checking))
            }
        }
        Button({ vm.pairOpen(code) }, enabled = code.length == 8 && !p.busy) { Text(stringResource(R.string.pair_open)) }
    }
}

@Composable
private fun PreviewStep(vm: MainViewModel, plan: PairPlan, onDone: () -> Unit, modifier: Modifier) {
    val pv = plan.pv
    val m = plan.merge
    val conflicts = plan.hosts.count { it.conflict != null }
    fun name(id: String) = plan.labels[id]?.takeIf { it.isNotBlank() && it != id }?.let { "$it ($id)" } ?: id
    LazyColumn(modifier, contentPadding = PaddingValues(16.dp), verticalArrangement = Arrangement.spacedBy(8.dp)) {
        item { Text(stringResource(R.string.import_counts, m.added.size, m.kept.size), style = MaterialTheme.typography.titleMedium) }
        if (pv != null) item { Text(stringResource(R.string.pair_from, pv.from.ifEmpty { "?" }, if (pv.ageS < 60uL) stringResource(R.string.pair_age_now) else stringResource(R.string.pair_age_min, (pv.ageS / 60uL).toInt())), style = MaterialTheme.typography.bodySmall) }
        item { Text(stringResource(R.string.import_note), style = MaterialTheme.typography.bodySmall) }
        if (plan.problems.isNotEmpty()) item { Problems(plan.problems) }
        if (pv != null && pv.dropped > 0u) item { Text(stringResource(R.string.pair_dropped, pv.dropped.toInt()), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall) }
        if (m.added.isNotEmpty()) {
            item { Header(R.string.import_new) }
            items(m.added.filter { it !in plan.alsoAdd }) { Text(name(it)) }
        }
        if (m.kept.isNotEmpty()) {
            item { Header(R.string.import_kept) }
            items(m.kept) { Text(name(it)) }
        }
        if (plan.deletedIds.isNotEmpty()) {
            item { Header(R.string.import_deleted) }
            item { Text(stringResource(R.string.import_deleted_hint), style = MaterialTheme.typography.bodySmall) }
            items(plan.deletedIds) { id ->
                Row(Modifier.fillMaxWidth().clickable { vm.pairToggle(id) }, verticalAlignment = Alignment.CenterVertically) {
                    Checkbox(id in plan.alsoAdd, { vm.pairToggle(id) })
                    Text(name(id))
                }
            }
        }
        if (conflicts > 0) item { Text(stringResource(R.string.pair_conflicts, conflicts), color = MaterialTheme.colorScheme.error) }
        if (pv != null) {
        // каждый хост со всеми отпечатками: подсаженный отпечаток должен быть виден до импорта
        item { Header(R.string.pair_hosts) }
        item { Text(stringResource(R.string.pair_hosts_note), style = MaterialTheme.typography.bodySmall) }
        if (plan.hosts.isEmpty()) item { Text(stringResource(R.string.pair_no_hosts), style = MaterialTheme.typography.bodySmall) }
        plan.hosts.forEach { ph ->
            item {
                Column {
                    val (target, via) = routeOf(ph.host.trustKey)
                    Text(ph.host.label, style = MaterialTheme.typography.titleSmall)
                    Text(if (via == null) target else stringResource(R.string.trusted_via, target, via), style = MaterialTheme.typography.bodySmall)
                    ph.host.fingerprints.forEach { Text(it, fontFamily = FontFamily.Monospace, fontSize = 12.sp) }
                    ph.conflict?.let {
                        Text(stringResource(R.string.pair_conflict_item, it), color = MaterialTheme.colorScheme.error, style = MaterialTheme.typography.bodySmall)
                    }
                    HorizontalDivider(Modifier.padding(top = 8.dp))
                }
            }
        }
        }
        item {
            Row(horizontalArrangement = Arrangement.spacedBy(12.dp)) {
                Button({ vm.pairImport(); onDone() }, enabled = m.added.isNotEmpty()) { Text(stringResource(R.string.pair_import)) }
                OutlinedButton({ vm.pairReset() }) { Text(stringResource(R.string.cancel)) }
            }
        }
    }
}
