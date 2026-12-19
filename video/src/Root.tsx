import { Composition } from "remotion";
import { Video, DURATION } from "./Video";
import { Nfc, NFC_DURATION } from "./Nfc";

export const Root = () => (
  <>
  <Composition id="Nfc" component={Nfc} durationInFrames={NFC_DURATION} fps={30} width={1280} height={720} />
  <Composition id="App52" component={Video} durationInFrames={DURATION} fps={30} width={1280} height={720} />
  </>
);
