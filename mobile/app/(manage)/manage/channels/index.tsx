import { ResourceList } from '../../../../src/manage/resource';
import { channelsSection } from '../../../../src/manage/sections';

export default function Route() {
  return <ResourceList config={channelsSection} />;
}
