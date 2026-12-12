import { useLocalSearchParams } from 'expo-router';
import { ResourceDetail } from '../../../../src/manage/resource';
import { pagesSection } from '../../../../src/manage/sections';

export default function Route() {
  const { id } = useLocalSearchParams<{ id: string }>();
  return <ResourceDetail config={pagesSection} id={String(id)} />;
}
