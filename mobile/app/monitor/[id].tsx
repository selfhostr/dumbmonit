import { useLocalSearchParams } from 'expo-router';
import { MonitorDetail } from '../../src/features/MonitorDetail';

export default function MonitorRoute() {
  const { id } = useLocalSearchParams<{ id: string }>();
  return <MonitorDetail id={String(id)} />;
}
