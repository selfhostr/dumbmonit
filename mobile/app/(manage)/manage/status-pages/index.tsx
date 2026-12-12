import { ResourceList } from '../../../../src/manage/resource';
import { pagesSection } from '../../../../src/manage/sections';

export default function Route() {
  return <ResourceList config={pagesSection} />;
}
