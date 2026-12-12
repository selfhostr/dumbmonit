import { useLocalSearchParams } from 'expo-router';
import { ResourceDetail } from '../../../../src/manage/resource';
import { rulesSection } from '../../../../src/manage/sections';

export default function Route() {
  const { id } = useLocalSearchParams<{ id: string }>();
  return <ResourceDetail config={rulesSection} id={String(id)} />;
}
