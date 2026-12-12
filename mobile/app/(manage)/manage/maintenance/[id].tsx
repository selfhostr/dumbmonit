import { useLocalSearchParams } from 'expo-router';
import { ResourceDetail } from '../../../../src/manage/resource';
import { windowsSection } from '../../../../src/manage/sections';

export default function Route() {
  const { id } = useLocalSearchParams<{ id: string }>();
  return <ResourceDetail config={windowsSection} id={String(id)} />;
}
