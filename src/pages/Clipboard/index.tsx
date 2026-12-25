import { useClipboardWindowEditableFocus } from "@/hooks/useClipboardWindowEditableFocus";
import { useCustomThemeStyle } from "@/hooks/useCustomThemeStyle";
import Footer from "./components/Footer";
import Group from "./components/Group";
import Header from "./components/Header";
import List from "./components/List";

const Clipboard = () => {
  useClipboardWindowEditableFocus();
  const style = useCustomThemeStyle();

  return (
    <div
      className="atlas-shell flex size-screen flex-col overflow-hidden"
      data-tauri-drag-region
      style={style}
    >
      <Header />

      <Group />

      <List />

      <Footer />
    </div>
  );
};

export default Clipboard;
