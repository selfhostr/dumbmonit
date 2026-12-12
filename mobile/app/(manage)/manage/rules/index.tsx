import { ResourceList } from '../../../../src/manage/resource';
import { rulesSection } from '../../../../src/manage/sections';

export default function Route() {
  return <ResourceList config={rulesSection} />;
}
