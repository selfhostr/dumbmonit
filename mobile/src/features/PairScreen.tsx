import { useCallback, useEffect, useRef, useState } from 'react';
import { Platform, View } from 'react-native';
import { CameraView, useCameraPermissions } from 'expo-camera';
import * as Clipboard from 'expo-clipboard';
import Constants from 'expo-constants';
import { useLocalSearchParams, useRouter } from 'expo-router';
import { completePairing, toApiError } from '../api';
import { m } from '../i18n/messages';
import { buildPairLink, isUnencrypted, parsePairLink, type PairLink, type PairParseError } from '../link';
import { useServers } from '../session/hooks';
import { addServer } from '../session/servers';
import { radius, space } from '../theme';
import { AppText, Banner, Button, Field, Screen } from '../ui';

function errorText(error: PairParseError): string {
  switch (error) {
    case 'bad_url':
      return m.mobile_pair_invalid_url();
    case 'no_code':
      return m.mobile_pair_invalid_code();
    case 'bad_pin':
      return m.mobile_pair_invalid_pin();
    default:
      return m.mobile_pair_invalid();
  }
}

function hostOf(baseUrl: string): string {
  return baseUrl.replace(/^https?:\/\//i, '');
}

export function PairScreen() {
  const router = useRouter();
  const params = useLocalSearchParams<{ u?: string; c?: string; p?: string }>();
  const { servers } = useServers();
  const [permission, requestPermission] = useCameraPermissions();
  const [scanning, setScanning] = useState(false);
  const [pasted, setPasted] = useState('');
  const [pending, setPending] = useState<PairLink | null>(null);
  const [busy, setBusy] = useState(false);
  const [message, setMessage] = useState<string | null>(null);
  const handled = useRef(false);

  const connect = useCallback(
    async (link: PairLink) => {
      setBusy(true);
      setMessage(null);
      try {
        const done = await completePairing(link, Constants.deviceName ?? (Platform.OS === 'ios' ? 'iPhone' : 'Android'));
        await addServer({
          // The server's own id: push payloads and the native keys (`server:<id>:…`) use it.
          id: done.server_id,
          name: hostOf(link.baseUrl),
          baseUrl: link.baseUrl,
          pin: link.pin,
          token: done.token,
          sessionId: String(done.session_id),
          user: done.user
        });
        setPending(null);
        router.replace('/(tabs)');
      } catch (cause) {
        const error = toApiError(cause);
        setMessage(error.code === 'pin_mismatch' || error.status === 0 ? `${error.message} ${error.hint}` : m.mobile_pair_failed_code());
      } finally {
        setBusy(false);
      }
    },
    [router]
  );

  /** A parsed link: plain http asks for confirmation first, everything else connects. */
  const start = useCallback(
    (link: PairLink) => {
      if (isUnencrypted(link.baseUrl)) setPending(link);
      else void connect(link);
    },
    [connect]
  );

  const accept = useCallback(
    (text: string) => {
      const result = parsePairLink(text);
      if (!result.ok) {
        setMessage(errorText(result.error));
        return;
      }
      start(result.link);
    },
    [start]
  );

  // Opened by a deep link (dumbmonit://pair?u=…&c=…&p=…): expo-router hands the query over.
  useEffect(() => {
    if (handled.current || !params.u || !params.c) return;
    handled.current = true;
    accept(buildPairLink({ baseUrl: params.u, code: params.c, pin: params.p ?? null }));
  }, [params.u, params.c, params.p, accept]);

  const scan = async () => {
    setMessage(null);
    const granted = permission?.granted ? permission : await requestPermission();
    if (granted.granted) {
      handled.current = false;
      setScanning(true);
    }
  };

  if (pending) {
    return (
      <Screen>
        <AppText variant="title">{hostOf(pending.baseUrl)}</AppText>
        <Banner tone="warn">{m.mobile_pair_unencrypted_confirm()}</Banner>
        {message ? <Banner tone="error">{message}</Banner> : null}
        <Button label={m.mobile_pair_continue()} busy={busy} onPress={() => void connect(pending)} />
        <Button label={m.mobile_cancel()} variant="ghost" onPress={() => setPending(null)} />
      </Screen>
    );
  }

  return (
    <Screen>
      <AppText variant="title">{m.mobile_pair_title()}</AppText>
      <AppText muted>{m.mobile_pair_lead()}</AppText>
      {message ? <Banner tone="error">{message}</Banner> : null}
      {busy ? <Banner>{m.mobile_pair_connecting()}</Banner> : null}

      {scanning ? (
        <View style={{ height: 320, borderRadius: radius.lg, overflow: 'hidden' }}>
          <CameraView
            style={{ flex: 1 }}
            facing="back"
            barcodeScannerSettings={{ barcodeTypes: ['qr'] }}
            onBarcodeScanned={({ data }) => {
              if (handled.current) return;
              handled.current = true;
              setScanning(false);
              accept(data);
            }}
          />
        </View>
      ) : (
        <Button label={m.mobile_pair_scan()} onPress={() => void scan()} />
      )}
      {permission && !permission.granted && !permission.canAskAgain ? <Banner tone="warn">{m.mobile_pair_camera_denied()}</Banner> : null}

      <View style={{ gap: space.sm, marginTop: space.md }}>
        <Field
          label={m.mobile_pair_paste_label()}
          placeholder="dumbmonit://pair?…"
          value={pasted}
          onChangeText={setPasted}
          keyboardType="url"
        />
        <View style={{ flexDirection: 'row', gap: space.sm }}>
          <Button
            label={m.mobile_pair_paste_clipboard()}
            variant="secondary"
            style={{ flex: 1 }}
            onPress={() => void Clipboard.getStringAsync().then(setPasted)}
          />
          <Button label={m.mobile_pair_connect()} style={{ flex: 1 }} disabled={!pasted.trim()} busy={busy} onPress={() => accept(pasted)} />
        </View>
      </View>
      {servers.length > 0 ? <Button label={m.mobile_back()} variant="ghost" onPress={() => router.back()} /> : null}
    </Screen>
  );
}
