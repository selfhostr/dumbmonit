import { useLocalSearchParams } from 'expo-router';
import { ResourceDetail } from '../../../../src/manage/resource';
import { monitorsSection } from '../../../../src/manage/sections';

export default function Route() {
  const { id } = useLocalSearchParams<{ id: string }>();
  return <ResourceDetail config={monitorsSection} id={String(id)} />;
}
