import { useLocalSearchParams } from 'expo-router';
import { AlertDetail } from '../../src/features/AlertDetail';

export default function AlertRoute() {
  const { fingerprint } = useLocalSearchParams<{ fingerprint: string }>();
  return <AlertDetail fingerprint={decodeURIComponent(String(fingerprint))} />;
}
