import { ScrollView } from "react-native";
import { Card, commonStyles, Muted, PageHeader, Screen, SectionTitle } from "../components";

export function TalkScreen() {
  return (
    <Screen>
      <PageHeader title="Talk" />
      <ScrollView contentContainerStyle={commonStyles.scroll}>
        <Card>
          <SectionTitle title="Not in the app yet" />
          <Muted>For the intercom, use the Talk tab on the crew page in this phone&apos;s web browser.</Muted>
        </Card>
      </ScrollView>
    </Screen>
  );
}
