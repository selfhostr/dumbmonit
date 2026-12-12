import { ResourceList } from '../../../../src/manage/resource';
import { reportsSection } from '../../../../src/manage/sections';

export default function Route() {
  return <ResourceList config={reportsSection} />;
}
