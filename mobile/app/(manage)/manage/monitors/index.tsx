import { ResourceList } from '../../../../src/manage/resource';
import { monitorsSection } from '../../../../src/manage/sections';

export default function Route() {
  return <ResourceList config={monitorsSection} />;
}
