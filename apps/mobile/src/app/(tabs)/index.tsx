import { useState } from "react";
import { router } from "expo-router";
import { HomeScreen, ProfileSheet } from "../../screens";

export default function HomeRoute() {
  const [profileOpen, setProfileOpen] = useState(false);
  return (
    <>
      <HomeScreen onProfile={() => setProfileOpen(true)} />
      <ProfileSheet
        visible={profileOpen}
        onClose={() => setProfileOpen(false)}
        onSignOut={() => {
          setProfileOpen(false);
          router.replace("/");
        }}
      />
    </>
  );
}
