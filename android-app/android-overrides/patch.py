#!/usr/bin/env python3
"""Aplica as partes do Android no projeto gerado por `tauri android init`.

- copia os arquivos Kotlin (MainActivity, ponte com o site, servico da voz com bolha e notificacao)
- acrescenta permissoes, o servico e o link sdyvoz:// no AndroidManifest.xml
Roda dentro de android-app/, depois do init e antes do build.
"""
import pathlib
import re
import shutil
import sys

raiz = pathlib.Path(__file__).resolve().parent.parent
gen = raiz / "gen" / "android" / "app" / "src" / "main"
pacote = gen / "java" / "app" / "sdyvoz" / "android"
manifest = gen / "AndroidManifest.xml"

if not manifest.exists():
    sys.exit("AndroidManifest.xml nao encontrado em " + str(manifest) + " (rodou o tauri android init?)")

pacote.mkdir(parents=True, exist_ok=True)
for kt in (raiz / "android-overrides" / "kotlin").glob("*.kt"):
    shutil.copy(kt, pacote / kt.name)
    print("copiado", kt.name)

xml = manifest.read_text(encoding="utf-8")

permissoes = [
    "android.permission.INTERNET",
    "android.permission.RECORD_AUDIO",
    "android.permission.MODIFY_AUDIO_SETTINGS",
    "android.permission.FOREGROUND_SERVICE",
    "android.permission.FOREGROUND_SERVICE_MICROPHONE",
    "android.permission.FOREGROUND_SERVICE_MEDIA_PLAYBACK",
    "android.permission.POST_NOTIFICATIONS",
    "android.permission.SYSTEM_ALERT_WINDOW",
    "android.permission.WAKE_LOCK",
]
novas = "".join(
    f'    <uses-permission android:name="{p}" />\n' for p in permissoes if f'"{p}"' not in xml
)
xml = re.sub(r"(<application)", novas + r"\1", xml, count=1)

servico = (
    '        <service android:name=".VozService" android:exported="false" '
    'android:foregroundServiceType="microphone|mediaPlayback" />\n'
)
if "VozService" not in xml:
    xml = xml.replace("</application>", servico + "    </application>", 1)

# link sdyvoz://join?t=CODIGO abre o app; uma instancia so
filtro = (
    "            <intent-filter>\n"
    '                <action android:name="android.intent.action.VIEW" />\n'
    '                <category android:name="android.intent.category.DEFAULT" />\n'
    '                <category android:name="android.intent.category.BROWSABLE" />\n'
    '                <data android:scheme="sdyvoz" android:host="join" />\n'
    "            </intent-filter>\n"
)
m = re.search(r"<activity\b[^>]*MainActivity[^>]*>", xml, re.S)
if not m:
    sys.exit("activity MainActivity nao encontrada no manifest")
tag = m.group(0)
nova_tag = tag
if "launchMode" not in nova_tag:
    nova_tag = nova_tag.replace("<activity", '<activity android:launchMode="singleTask"', 1)
if 'android:scheme="sdyvoz"' not in xml:
    xml = xml.replace(tag, nova_tag + "\n" + filtro, 1)
else:
    xml = xml.replace(tag, nova_tag, 1)

manifest.write_text(xml, encoding="utf-8")
print("manifest atualizado")
