import { useLocalSearchParams } from 'expo-router';
import { ResourceDetail } from '../../../../src/manage/resource';
import { reportsSection } from '../../../../src/manage/sections';

export default function Route() {
  const { id } = useLocalSearchParams<{ id: string }>();
  return <ResourceDetail config={reportsSection} id={String(id)} />;
}
