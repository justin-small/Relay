import { ScrollView } from "react-native";
import { Card, commonStyles, Muted, PageHeader, Screen, SectionTitle } from "../components";

export function TalkScreen() {
  return (
    <Screen>
      <PageHeader title="Talk" />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        <Card>
          <SectionTitle title="Intercom is on the crew page" />
          <Muted>For the intercom, use the Talk tab on the crew page in this device&apos;s web browser.</Muted>
        </Card>
      </ScrollView>
    </Screen>
  );
}
