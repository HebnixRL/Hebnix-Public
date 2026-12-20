package menus
{
   import com.greensock.TweenLite;
   import com.greensock.TweenMax;
   import flash.display.DisplayObject;
   import flash.display.Graphics;
   import flash.display.InteractiveObject;
   import flash.display.MovieClip;
   import flash.display.Shape;
   import flash.display.Sprite;
   import flash.events.Event;
   import flash.geom.Matrix;
   import flash.system.ApplicationDomain;
   import flash.text.TextField;
   import flash.text.TextFormat;
   import flash.utils.getDefinitionByName;
   import flash.utils.getTimer;
   import projectx.api.InputTypes;
   import projectx.api.ShellAPI;
   import projectx.controls.ImageLoader;
   import projectx.controls.SimpleLabel;
   import projectx.core.UIMenu;
   import projectx.core.UIScreen;
   import projectx.events.ButtonLegendEvent;
   import projectx.events.InteractionEvent;
   import projectx.managers.InteractionManager;
   import projectx.managers.SystemIconManager;
   import projectx.utils.GameUtils;
   import projectx.utils.TextFieldUtils;
   import scaleform.clik.constants.InputValue;
   import scaleform.clik.constants.NavigationCode;
   import scaleform.clik.controls.Button;
   import scaleform.clik.controls.ScrollBar;
   import scaleform.clik.controls.ScrollingList;
   import scaleform.clik.core.UIComponent;
   import scaleform.clik.data.DataProvider;
   import scaleform.clik.events.ButtonEvent;
   import scaleform.clik.events.InputEvent;
   import scaleform.clik.events.ListEvent;
   import scaleform.clik.interfaces.IListItemRenderer;
   import scaleform.clik.managers.InputDelegate;
   import tagame.api.DevUtil;
   import tagame.api.Shell;
   import tagame.api.Workshop;
   import tagame.api.WorkshopItems;
   import tagame.api.WorkshopItemsRow;
   import tagame.constants.Controller;
   import tagame.controls.ButtonLegend;
   import tagame.controls.LegendElement;
   import tagame.core.ITAGameShell;
   import tagame.core.TAGameShellInstance;
   import tagame.data.ButtonLegendData;
   
   public class WorkshopMenu extends UIMenu
   {
      
      private static var s_stringNoItems:String = LOCTEXT("NoWorkshopMapsDescription","You have no maps downloaded.");
      
      private static var s_stringYes:String = LOCTEXT("Yes","Yes");
      
      private static var s_stringNo:String = LOCTEXT("No","No");
      
      private const s_backgroundHeightBuffer:int = 15;
      
      public var titleLabel:SimpleLabel;
      
      public var loadingLabel:SimpleLabel;
      
      public var loadingIcon:MovieClip;
      
      public var closeButton:Button;
      
      public var workshopItemsList:ScrollingList;
      
      public var scrollBar:ScrollBar;
      
      public var background:MovieClip;
      
      protected var m_currentIndex:int = -1;
      
      protected var m_shell:ITAGameShell;
      
      protected var m_selectedWorkshopItemId:String = "";
      
      private var _buttonLegend:ButtonLegend;
      
      public var hbxMode:int;
      
      public var hbxOnBox:Boolean;
      
      public var hbxSearch:*;
      
      public var hbxLabel:TextField;
      
      public var hbxBoxes:Array;
      
      public var hbxShown:Array;
      
      public var hbxTicks:Object;
      
      public var hbxDl:Boolean;
      
      public var hbxLegDl:Boolean;
      
      public var hbxGrid:Sprite;
      
      public var hbxCards:Array;
      
      public var hbxRows:Array;
      
      public var hbxPageLbl:TextField;
      
      public var hbxFoot:TextField;
      
      public var hbxBgSave:Array;
      
      public var hbxPage:int;
      
      public var hbxSel:int;
      
      public var hbxAsked:Object;

      public var hbxGridLeg:Array;

      public var hbxSelBg:Array;

      public var hbxFades:Array;

      // the downloader search last sent to Hebnix, and until when the list reloads for its results
      public var hbxQuery:String = "";

      public var hbxReloadAt:int;

      public var hbxReloadUntil:int;

      public function WorkshopMenu()
      {
         captureAllInput = true;
         super();
         this.loadingIcon = this.loadingLabel["icon"];
         this.workshopItemsList.itemRendererName = "WorkshopItemRendererMovie";
         this.workshopItemsList.spacing = 74;
         this.workshopItemsList.scrollBar = this.scrollBar;
         this.m_shell = TAGameShellInstance.get();
         this.m_shell = TAGameShellInstance.get();
         if(this.m_shell != null)
         {
            this._buttonLegend = this.m_shell.buttonLegend;
         }
         this.closeButton.focusable = false;
         this.closeButton.visible = GameUtils.getCurrentPlatform(GameUtils.PLATFORM_PC);
      }
      
      override protected function configUI() : void
      {
         super.configUI();
         this.titleLabel.text = LOCTEXT("WorkshopMaps","Workshop Maps").toUpperCase();
         this.loadingLabel.text = LOCTEXT("Loading","Loading").toUpperCase() + "...";
         this.loadingIcon.x = this.loadingLabel.x + (this.loadingLabel.width - this.loadingLabel.textWidth - this.loadingIcon.width * 0.5);
         this.background.height = this.s_backgroundHeightBuffer;
      }
      
      override protected function handleAddedToStage(param1:Event) : void
      {
         super.handleAddedToStage(param1);
         Workshop.LoadAllWorkshopMapData();
         WorkshopItems.registerOnTableChanged(this.handleWorkshopItemsChanged);
         this.handleWorkshopItemsChanged();
         this.workshopItemsList.addEventListener(ListEvent.ITEM_CLICK,this.handleItemClick);
         this.workshopItemsList.addEventListener(ListEvent.INDEX_CHANGE,this.handleIndexChange);
         this.workshopItemsList.addEventListener(ListEvent.ITEM_RIGHT_CLICK,this.hbxRight);
         InteractionManager.getInstance().addEventListener(InteractionEvent.INPUT_TYPE_CHANGED,this.handleInputTypeChanged,false,0,true);
         this.closeButton.addEventListener(ButtonEvent.CLICK,close);
         currentFocus = this.workshopItemsList;
         this.handleInputTypeChanged();
      }
      
      override protected function handleRemovedFromStage(param1:Event) : void
      {
         super.handleRemovedFromStage(param1);
         WorkshopItems.unregisterCallback(this.handleWorkshopItemsChanged);
         this.workshopItemsList.removeEventListener(ListEvent.ITEM_CLICK,this.handleItemClick);
         InteractionManager.getInstance().removeEventListener(InteractionEvent.INPUT_TYPE_CHANGED,this.handleInputTypeChanged);
         this.closeButton.removeEventListener(ButtonEvent.CLICK,close);
      }
      
      override protected function addEventListeners() : void
      {
         super.addEventListeners();
         if(this._buttonLegend)
         {
            this._buttonLegend.addEventListener(ButtonLegendEvent.GO_BACK,close);
         }
         InputDelegate.getInstance().addEventListener(InputEvent.INPUT,this.hbxInput,false,100,false);
      }
      
      override protected function removeEventListeners() : void
      {
         super.removeEventListeners();
         if(this._buttonLegend)
         {
            this._buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,close);
            this._buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,this.hbxDlKey);
         }
         InputDelegate.getInstance().removeEventListener(InputEvent.INPUT,this.hbxInput,false);
         this.hbxLegendOff();
      }
      
      override protected function handleStageResized(param1:Event = null) : void
      {
         super.handleStageResized(param1);
         this.x = UIScreen.ContentStageWidth * 0.5;
         this.y = (UIScreen.ContentStageHeight - this.background.height) * 0.5;
      }
      
      protected function handleWorkshopItemsChanged() : void
      {
         if(this.hbxDl)
         {
            // search results landing while the downloader is open: redraw only when they add cards
            var _loc9_:Array = this.hbxGridMatch();
            if(_loc9_.length != this.hbxRows.length)
            {
               this.hbxRows = _loc9_;
               this.hbxGridSet(this.hbxPage,this.hbxSel);
            }
            return;
         }
         this.loadingIcon.visible = false;
         this.loadingLabel.text = s_stringNoItems;
         var _loc1_:Array = WorkshopItems.getAllRows();
         _loc1_ = this.hbxVisible(_loc1_);
         this.workshopItemsList.dataProvider = new DataProvider(_loc1_);
         var _loc2_:int = int(_loc1_.length);
         if(_loc2_ > 0)
         {
            this.loadingLabel.visible = false;
            this.workshopItemsList.rowCount = Math.min(_loc2_,5);
            if(this.m_currentIndex >= 0)
            {
               this.workshopItemsList.selectedIndex = this.m_currentIndex;
            }
            else
            {
               this.workshopItemsList.selectedIndex = 0;
            }
            this.background.height = this.workshopItemsList.y + this.workshopItemsList.height + this.s_backgroundHeightBuffer;
         }
         else
         {
            this.loadingLabel.visible = true;
            this.background.height = this.loadingLabel.y + this.loadingLabel.height + this.s_backgroundHeightBuffer;
         }
         this.background.width = _loc2_ > 5 ? 584 : 570;
         this.background.x = this.background.width * -0.5;
         this.closeButton.x = this.background.width * 0.5 - 50;
         this.workshopItemsList.x = this.background.x + 9;
         this.scrollBar.x = this.workshopItemsList.x + this.workshopItemsList.width;
         this.scrollBar.height = this.workshopItemsList.height;
         this.hbxInit();
         this.hbxLayout();
         this.handleStageResized();
      }
      
      override protected function handleInputTypeChanged(param1:InteractionEvent = null) : void
      {
         TweenLite.killTweensOf(this.closeButton,false,{"autoAlpha":true});
         var _loc2_:Number = ShellAPI.inputType == InputTypes.PC ? 1 : 0;
         TweenLite.to(this.closeButton,0.1,{"autoAlpha":_loc2_});
         this.hbxInputChanged();
      }
      
      protected function handleItemClick(param1:ListEvent) : void
      {
         var _loc2_:WorkshopItemsRow = param1.itemData as WorkshopItemsRow;
         if(_loc2_)
         {
            if(!this.hbxDl)
            {
               if(_loc2_.Filename.indexOf("h") >= 0)
               {
                  this.hbxHost(_loc2_);
               }
               else
               {
                  Workshop.LoadWorkshopMap(_loc2_.FullPath);
               }
            }
         }
      }
      
      protected function handleIndexChange(param1:ListEvent) : void
      {
         this.m_currentIndex = param1.index;
      }
      
      public function hbxState(param1:*) : *
      {
         var _loc2_:* = this.hbxTicks[param1.FullPath];
         if(_loc2_ === undefined)
         {
            return param1.Filename.indexOf("t") >= 0;
         }
         return Boolean(_loc2_);
      }
      
      public function hbxToggleRow(param1:*) : void
      {
      }
      
      public function hbxHost(param1:*) : void
      {
         if(param1)
         {
            if(this.hbxState(param1))
            {
               Workshop.LoadWorkshopMap(param1.ItemPath);
            }
            else
            {
               DevUtil.Log("HBXHOSTREQ",param1.FullPath);
               DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
               DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
               DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
               DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
               DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
               DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
            }
         }
      }
      
      public function hbxPath(param1:*) : *
      {
         if(this.hbxState(param1))
         {
            return param1.ItemPath;
         }
         return param1.FullPath + "?HbxHost.txt";
      }
      
      public function hbxDraw(param1:Sprite, param2:Boolean) : void
      {
         var _loc3_:Graphics = param1.graphics;
         _loc3_.clear();
         _loc3_.beginFill(399142,1);
         _loc3_.lineStyle(2,8180735);
         _loc3_.drawRect(0,0,22,22);
         _loc3_.endFill();
         if(param2)
         {
            _loc3_.lineStyle(3,16777215);
            _loc3_.moveTo(4,11);
            _loc3_.lineTo(9,16);
            _loc3_.lineTo(18,4);
         }
      }
      
      public function hbxInit() : void
      {
         if(!this.hbxBoxes)
         {
            this.hbxBoxes = [];
            this.hbxShown = [];
            this.hbxTicks = {};
            var _loc1_:int = 0;
            while(_loc1_ < 5)
            {
               var _loc2_:Object = new (getDefinitionByName("OptionsCheckBoxMovie"))();
               _loc2_.addEventListener(ButtonEvent.CLICK,this.hbxBoxClick);
               this.addChild(_loc2_);
               this.hbxBoxes.push(_loc2_);
               _loc1_++;
            }
            this.addEventListener("enterFrame",this.hbxUpdate);
         }
      }
      
      public function hbxUpdate(param1:*) : void
      {
         if(this.hbxDl && this.hbxReloadUntil > 0 && getTimer() >= this.hbxReloadAt)
         {
            this.hbxReloadAt = getTimer() + 1000;
            if(getTimer() > this.hbxReloadUntil)
            {
               this.hbxReloadUntil = 0;
            }
            Workshop.LoadAllWorkshopMapData();
         }
         if(UIMenu.getActiveMenu() === this)
         {
            if(this.hbxMode == 0)
            {
               this.hbxLegendOn();
            }
         }
         else
         {
            this.hbxMode = 0;
         }
         var _loc2_:int = 0;
         while(_loc2_ < 5)
         {
            var _loc5_:int = this.workshopItemsList.scrollPosition + _loc2_;
            var _loc4_:* = this.hbxBoxes[_loc2_];
            var _loc3_:* = null;
            if(_loc2_ < this.workshopItemsList.rowCount)
            {
               if(_loc5_ < this.workshopItemsList.dataProvider.length)
               {
                  _loc3_ = this.workshopItemsList.dataProvider.requestItemAt(_loc5_);
               }
            }
            if(this.hbxDl)
            {
               _loc3_ = null;
            }
            _loc4_.visible = false;
            if(_loc3_)
            {
               var _loc7_:IListItemRenderer = this.workshopItemsList.getRendererAt(_loc2_);
               if(_loc7_)
               {
                  _loc4_.x = this.workshopItemsList.x + this.workshopItemsList.width + 10;
                  _loc4_.y = this.workshopItemsList.y + _loc7_.y + (_loc7_.height - _loc4_.height) / 2;
                  var _loc6_:Boolean = this.hbxState(_loc3_);
                  if(_loc4_.selected !== _loc6_)
                  {
                     _loc4_.selected = _loc6_;
                  }
                  var _loc8_:* = this.hbxOnBox && _loc5_ == this.workshopItemsList.selectedIndex ? 1 : 0;
                  if(_loc4_.focused != _loc8_)
                  {
                     _loc4_.focused = _loc8_;
                  }
               }
            }
            _loc2_++;
         }
      }
      
      public function hbxBoxClick(param1:*) : void
      {
         var _loc2_:int = this.hbxBoxes.indexOf(param1.currentTarget);
         this.hbxToggleRow(this.workshopItemsList.dataProvider.requestItemAt(this.workshopItemsList.scrollPosition + _loc2_));
      }
      
      public function hbxLayout() : void
      {
         if(this.workshopItemsList.dataProvider.length > 0)
         {
            this.background.width += 76;
            this.background.x = this.background.width * -0.5;
            this.closeButton.x = this.background.width * 0.5 - 50;
            this.workshopItemsList.x = this.background.x + 9;
            this.scrollBar.x = this.workshopItemsList.x + this.workshopItemsList.width + 56;
            this.hbxMake();
         }
      }
      
      public function hbxInput(param1:*) : void
      {
         var _loc2_:* = param1.details;
         var _loc3_:* = _loc2_.navEquivalent;
         var _loc4_:* = _loc2_.value;
         if(this.hbxDl)
         {
            this.hbxGridKey(_loc3_,_loc4_,_loc2_.code);
            param1.handled = true;
         }
         else if(_loc3_ == NavigationCode.GAMEPAD_L3)
         {
            if(_loc4_ == InputValue.KEY_UP)
            {
               param1.handled = true;
               this.hbxToggleDl();
            }
         }
         else if(_loc3_ == NavigationCode.GAMEPAD_Y)
         {
            if(_loc4_ == InputValue.KEY_UP)
            {
               param1.handled = true;
               this.hbxHost(this.workshopItemsList.dataProvider.requestItemAt(this.workshopItemsList.selectedIndex));
            }
         }
         else if(_loc3_ == NavigationCode.RIGHT)
         {
            if(_loc4_ == InputValue.KEY_DOWN)
            {
               this.hbxOnBox = true;
            }
         }
         else if(_loc3_ == NavigationCode.LEFT)
         {
            if(_loc4_ == InputValue.KEY_DOWN)
            {
               this.hbxOnBox = false;
            }
         }
         else if(this.hbxOnBox)
         {
            while(true)
            {
               if(_loc3_ != NavigationCode.ENTER)
               {
                  if(_loc3_ != NavigationCode.GAMEPAD_A)
                  {
                     break;
                  }
               }
               param1.handled = true;
               if(_loc4_ == InputValue.KEY_UP)
               {
                  this.hbxToggleRow(this.workshopItemsList.dataProvider.requestItemAt(this.workshopItemsList.selectedIndex));
               }
               break;
            }
         }
      }
      
      public function hbxRight(param1:ListEvent) : void
      {
         this.hbxHost(param1.itemData);
      }
      
      public function hbxHostKey(param1:*) : void
      {
         this.hbxHost(this.workshopItemsList.dataProvider.requestItemAt(this.workshopItemsList.selectedIndex));
      }
      
      public function hbxMake() : void
      {
         if(!this.hbxSearch)
         {
            var _loc2_:TextFormat = this.titleLabel.textField.defaultTextFormat;
            if(ApplicationDomain.currentDomain.hasDefinition("ModalSearchTextInput"))
            {
               var _loc1_:* = new (getDefinitionByName("ModalSearchTextInput"))();
               _loc1_.keyboardTitleText = "SEARCH";
               _loc1_.defaultText = "";
               _loc1_.addEventListener("change",this.hbxFilter);
               _loc1_.setSize(190,42);
            }
            else
            {
               _loc1_ = new TextField();
               _loc1_.type = "input";
               _loc1_.border = true;
               _loc1_.borderColor = 5017792;
               _loc1_.background = true;
               _loc1_.backgroundColor = 660275;
               _loc1_.textColor = 16777215;
               _loc1_.width = 170;
               _loc1_.height = 26;
               _loc2_ = this.titleLabel.textField.defaultTextFormat;
               _loc2_.size = 20;
               _loc2_.align = "left";
               _loc1_.defaultTextFormat = _loc2_;
               _loc1_.text = "SEARCH";
               _loc1_.addEventListener("change",this.hbxFilter);
               _loc1_.addEventListener("focusIn",this.hbxSearchFocus);
               _loc1_.addEventListener("focusOut",this.hbxSearchBlur);
            }
            this.hbxSearch = _loc1_;
            this.addChild(_loc1_);
            var _loc3_:TextField = new TextField();
            _loc3_.selectable = false;
            _loc3_.width = 90;
            _loc3_.height = 24;
            _loc2_.size = 14;
            _loc3_.defaultTextFormat = _loc2_;
            _loc3_.textColor = 12181503;
            _loc3_.text = "";
            this.hbxLabel = _loc3_;
            this.addChild(_loc3_);
         }
         this.hbxLabel.x = this.workshopItemsList.x + this.workshopItemsList.width + 5;
         this.hbxLabel.y = this.workshopItemsList.y - 26;
         this.hbxSearch.x = this.background.x + 24;
         this.hbxSearch.y = this.titleLabel.y + 16;
      }
      
      public function hbxFilter(param1:*) : void
      {
         if(this.hbxDl)
         {
            this.hbxGridRows();
         }
         else
         {
            var _loc2_:Array = this.hbxVisible(WorkshopItems.getAllRows());
            var _loc3_:* = this.hbxSearch.text.toLowerCase();
            var _loc4_:Array = [];
            var _loc5_:int = 0;
            for(; _loc5_ < _loc2_.length; _loc5_++)
            {
               var _loc6_:* = _loc2_[_loc5_];
               if(_loc3_.length != 0)
               {
                  if(String(_loc6_.Title).toLowerCase().indexOf(_loc3_) < 0)
                  {
                     continue;
                  }
               }
               _loc4_.push(_loc6_);
            }
            this.workshopItemsList.dataProvider = new DataProvider(_loc4_);
            this.loadingLabel.visible = _loc4_.length == 0;
            this.workshopItemsList.rowCount = Math.min(_loc4_.length,5);
            if(_loc4_.length > 0)
            {
               this.workshopItemsList.selectedIndex = 0;
            }
         }
      }
      
      public function hbxSearchFocus(param1:*) : void
      {
         if(this.hbxSearch.text == "SEARCH")
         {
            this.hbxSearch.text = "";
         }
      }
      
      public function hbxSearchBlur(param1:*) : void
      {
         if(this.hbxSearch.text.length == 0)
         {
            this.hbxSearch.text = "SEARCH";
         }
      }
      
      public function hbxIcon() : void
      {
         var _loc1_:LegendElement = this._buttonLegend.getElement(this._buttonLegend.numElements - 1);
         if(_loc1_)
         {
            var _loc2_:int = 0;
            while(_loc2_ < _loc1_.numChildren)
            {
               var _loc3_:DisplayObject = _loc1_.getChildAt(_loc2_);
               if(_loc3_ is UIComponent)
               {
                  var _loc4_:* = _loc3_.textField;
                  if(_loc4_)
                  {
                     SystemIconManager.replaceMarkupWithIcons(_loc4_,1.4,-2);
                  }
               }
               _loc2_++;
            }
         }
      }
      
      // the downloader's actions in the game's own legend: buttons on PC, prompts on a pad
      public function hbxGridLegendOn() : void
      {
         var _loc1_:Array = [new ButtonLegendData("DOWNLOAD",Controller.A,"HbxGDl")];
         if(ShellAPI.inputType == InputTypes.PC)
         {
            this.hbxMode = 1;
            _loc1_.push(new ButtonLegendData("PREVIOUS PAGE","HbxGPrev","HbxGPrev"));
            _loc1_.push(new ButtonLegendData("NEXT PAGE","HbxGNext","HbxGNext"));
         }
         else
         {
            this.hbxMode = 2;
            _loc1_.push(new ButtonLegendData("SEARCH",Controller.Y,"HbxGFind"));
            // the element draws its own LB glyph; the label adds RB beside it
            _loc1_.push(new ButtonLegendData("GP_RShoulder  PAGE",Controller.LB,"HbxGNext"));
         }
         this.hbxGridLeg = _loc1_;
         this._buttonLegend.addElements(_loc1_);
         this._buttonLegend.addEventListener("HbxGDl",this.hbxGridDlKey);
         this._buttonLegend.addEventListener("HbxGPrev",this.hbxGridPrevKey);
         this._buttonLegend.addEventListener("HbxGNext",this.hbxGridNextKey);
         this._buttonLegend.addEventListener("HbxGFind",this.hbxGridFindKey);
      }

      public function hbxGridLegendOff() : void
      {
         for each(var _loc1_:ButtonLegendData in this.hbxGridLeg)
         {
            this._buttonLegend.removeElementByGamepadMarkup(_loc1_.gamepadMarkup);
         }
         this.hbxGridLeg = null;
         this._buttonLegend.removeEventListener("HbxGDl",this.hbxGridDlKey);
         this._buttonLegend.removeEventListener("HbxGPrev",this.hbxGridPrevKey);
         this._buttonLegend.removeEventListener("HbxGNext",this.hbxGridNextKey);
         this._buttonLegend.removeEventListener("HbxGFind",this.hbxGridFindKey);
         this.hbxMode = 0;
      }

      public function hbxGridDlKey(param1:*) : void
      {
         this.hbxGridGo();
      }

      public function hbxGridPrevKey(param1:*) : void
      {
         this.hbxGridSet(this.hbxPage - 1,this.hbxSel);
      }

      public function hbxGridNextKey(param1:*) : void
      {
         this.hbxGridSet(this.hbxPage + 1,this.hbxSel);
      }

      public function hbxGridFindKey(param1:*) : void
      {
         this.hbxKeyboard();
      }

      public function hbxLegendOn() : void
      {
         if(this._buttonLegend && this.hbxDl)
         {
            this.hbxGridLegendOn();
         }
         else if(this._buttonLegend)
         {
            if(this.hbxCountDl() > 0)
            {
               if(ShellAPI.inputType == InputTypes.PC)
               {
                  var _loc1_:String = "HbxDl";
               }
               else
               {
                  _loc1_ = Controller.LThumb;
               }
               this.hbxLegDl = true;
               this._buttonLegend.addElements([new ButtonLegendData("DOWNLOAD MAPS",_loc1_,"HbxDl")]);
               this._buttonLegend.addEventListener("HbxDl",this.hbxDlKey);
            }
            if(ShellAPI.inputType == InputTypes.PC)
            {
               this.hbxMode = 1;
               this._buttonLegend.addElements([new ButtonLegendData("RMouse  HOST LAN","RMouse","HbxHost")]);
            }
            else
            {
               this.hbxMode = 2;
               this._buttonLegend.addElements([new ButtonLegendData("HOST LAN",Controller.Y,"HbxHost")]);
            }
            this._buttonLegend.addEventListener("HbxHost",this.hbxHostKey);
            if(this.hbxMode == 1)
            {
               this.hbxIcon();
            }
         }
      }
      
      public function hbxLegendOff() : void
      {
         if(this._buttonLegend && this.hbxGridLeg)
         {
            this.hbxGridLegendOff();
         }
         else if(this._buttonLegend)
         {
            if(this.hbxLegDl)
            {
               var _loc1_:String = null;
               if(this.hbxMode == 1)
               {
                  _loc1_ = "HbxDl";
               }
               if(this.hbxMode == 2)
               {
                  _loc1_ = Controller.LThumb;
               }
               this._buttonLegend.removeEventListener("HbxDl",this.hbxDlKey);
               if(_loc1_)
               {
                  this._buttonLegend.removeElementByGamepadMarkup(_loc1_);
               }
               this.hbxLegDl = false;
            }
            this._buttonLegend.removeEventListener("HbxHost",this.hbxHostKey);
            if(this.hbxMode == 1)
            {
               this._buttonLegend.removeElementByGamepadMarkup("RMouse");
            }
            else if(this.hbxMode == 2)
            {
               this._buttonLegend.removeElementByGamepadMarkup(Controller.Y);
            }
            this.hbxMode = 0;
         }
      }
      
      public function hbxInputChanged() : void
      {
         if(this.hbxMode != 0)
         {
            if(UIMenu.getActiveMenu() === this)
            {
               this.hbxLegendOff();
               this.hbxLegendOn();
            }
            else
            {
               this.hbxMode = 0;
            }
         }
      }
      
      public function hbxVisible(param1:*) : *
      {
         var _loc2_:Array = [];
         var _loc3_:int = 0;
         while(_loc3_ < param1.length)
         {
            var _loc4_:* = param1[_loc3_];
            if(String(_loc4_.Filename).indexOf("D") < 0)
            {
               _loc2_.push(_loc4_);
            }
            _loc3_++;
         }
         return _loc2_;
      }
      
      public function hbxCountDl() : int
      {
         var _loc1_:Array = WorkshopItems.getAllRows();
         var _loc2_:int = 0;
         var _loc3_:int = 0;
         while(_loc2_ < _loc1_.length)
         {
            if(String(_loc1_[_loc2_].Filename).indexOf("D") >= 0)
            {
               _loc3_++;
            }
            _loc2_++;
         }
         return _loc3_;
      }
      
      public function hbxToggleDl() : void
      {
         if(!this.hbxDl)
         {
            this.hbxGridOpen();
         }
         else
         {
            this.hbxGridClose();
         }
      }
      
      public function hbxDlKey(param1:*) : void
      {
         this.hbxToggleDl();
      }
      
      public function hbxDownload(param1:*) : void
      {
         if(param1)
         {
            DevUtil.Log("HBXDL",param1.FullPath);
            DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
            DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
            DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
            DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
            DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
            DevUtil.Log("HBXPAD","                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                                    ");
            this.hbxAsked[param1.FullPath] = true;
            this.hbxGridDraw();
         }
      }
      
      public function hbxMkText(param1:*, param2:*, param3:*, param4:*, param5:*, param6:*, param7:*, param8:*) : *
      {
         var _loc9_:TextField = new TextField();
         _loc9_.selectable = false;
         _loc9_.mouseEnabled = false;
         _loc9_.wordWrap = true;
         _loc9_.x = param1;
         _loc9_.y = param2;
         _loc9_.width = param3;
         _loc9_.height = param4;
         var _loc10_:* = param8.defaultTextFormat;
         _loc10_.size = param5;
         _loc10_.align = param7;
         _loc9_.defaultTextFormat = _loc10_;
         _loc9_.textColor = param6;
         return _loc9_;
      }
      
      public function hbxGridMake() : void
      {
         if(!this.hbxGrid)
         {
            var _loc1_:Sprite = new Sprite();
            this.hbxGrid = _loc1_;
            var _loc6_:Graphics = _loc1_.graphics;
            _loc6_.beginFill(0,0);
            _loc6_.drawRect(0,0,1100,650);
            _loc6_.endFill();
            _loc1_.visible = false;
            var _loc9_:WorkshopItemRendererMovie = new WorkshopItemRendererMovie();
            var _loc5_:Array = [];
            this.hbxCards = _loc5_;
            this.hbxSelBg = [];
            this.hbxFades = [];
            this.hbxAsked = {};
            // the card's lean, as a skew about its middle
            var lean:Number = Math.tan(-3 / 180 * Math.PI);
            var _loc2_:int = 0;
            while(_loc2_ < 8)
            {
               var _loc3_:Sprite = new Sprite();
               // 24px under the last row, like the sides
               _loc3_.transform.matrix = new Matrix(1,0,lean,1,24 + _loc2_ % 4 * 266 - lean * 254 / 2,104 + int(_loc2_ / 4) * 268);
               _loc3_.buttonMode = true;
               _loc3_.mouseChildren = false;
               _loc3_.addEventListener("click",this.hbxCardClick);
               _loc3_.addEventListener("rollOver",this.hbxCardOver);
               // the list row's own shading, measured off its 9-slice: flat for the top half,
               // then a glow that builds toward the bottom edge
               var shade:Matrix = new Matrix();
               shade.createGradientBox(250,254,Math.PI / 2);
               _loc6_ = _loc3_.graphics;
               _loc6_.beginGradientFill("linear",[1788267,1854060,2118265,2382984],[1,1,1,1],[0,140,217,255],shade);
               _loc6_.lineStyle(2,3968200);
               _loc6_.drawRect(0,0,250,254);
               _loc6_.endFill();
               // the selected look sits over the plain one and fades in
               var sel:Shape = new Shape();
               _loc6_ = sel.graphics;
               _loc6_.beginGradientFill("linear",[12775679,12841471,13497343,14350335],[1,1,1,1],[0,140,217,255],shade);
               _loc6_.lineStyle(3,16777215);
               _loc6_.drawRect(0,0,250,254);
               _loc6_.endFill();
               sel.alpha = 0;
               _loc3_.addChild(sel);
               this.hbxSelBg.push(sel);
               this.hbxFades.push({"t":0,"to":0});
               _loc3_.addChild(this.hbxMkText(2,154,246,46,18,16777215,"left",_loc9_.titleTextField));
               _loc3_.addChild(this.hbxMkText(2,204,246,22,13,16777215,"left",_loc9_.descTextField));
               _loc3_.addChild(this.hbxMkText(2,226,246,22,13,16777215,"left",_loc9_.authorNameTextField));
               var _loc7_:ImageLoader = new ImageLoader();
               var _loc8_:Sprite = new Sprite();
               _loc6_ = _loc8_.graphics;
               _loc6_.beginFill(0,0);
               _loc6_.drawRect(0,0,246,150);
               _loc6_.endFill();
               _loc7_.imageContainer = _loc8_;
               _loc7_.addChild(_loc8_);
               _loc7_.x = 2;
               _loc7_.y = 2;
               _loc3_.addChild(_loc7_);
               _loc5_.push(_loc3_);
               _loc1_.addChild(_loc3_);
               _loc2_++;
            }
            var _loc4_:* = this.hbxMkText(24,8,640,56,44,16777215,"left",this.titleLabel.textField);
            _loc4_.text = "WORKSHOP DOWNLOADER";
            _loc1_.addChild(_loc4_);
            _loc4_ = this.hbxMkText(28,64,640,28,17,11064575,"left",_loc9_.descTextField);
            _loc4_.text = "Download a workshop map directly into your game!";
            _loc1_.addChild(_loc4_);
            _loc4_ = this.hbxMkText(700,66,376,26,17,11064575,"right",_loc9_.descTextField);
            _loc4_.text = "";
            this.hbxPageLbl = _loc4_;
            _loc1_.addChild(_loc4_);
         }
      }
      
      public function hbxGridDraw() : void
      {
         var _loc6_:int = int(this.hbxRows.length);
         var _loc1_:int = 0;
         while(_loc1_ < 8)
         {
            var _loc2_:* = this.hbxCards[_loc1_];
            var _loc4_:int = this.hbxPage * 8 + _loc1_;
            if(_loc4_ >= _loc6_)
            {
               _loc2_.visible = false;
            }
            else
            {
               _loc2_.visible = true;
               var _loc3_:* = this.hbxRows[_loc4_];
               _loc2_.getChildAt(1).text = String(_loc3_.Title).toUpperCase();
               _loc2_.getChildAt(3).text = "Submitted by " + String(_loc3_.AuthorName);
               if(this.hbxAsked[_loc3_.FullPath])
               {
                  var _loc12_:String = "DOWNLOADING IN HEBNIX...";
               }
               else
               {
                  _loc12_ = String(_loc3_.Description);
               }
               _loc2_.getChildAt(2).text = _loc12_;
               TextFieldUtils.truncate(_loc2_.getChildAt(2));
               if(_loc3_.Preview)
               {
                  var _loc13_:String = String(_loc3_.Preview);
               }
               else
               {
                  _loc13_ = "";
               }
               _loc2_.getChildAt(4).image = _loc13_;
               var fade:Object = this.hbxFades[_loc1_];
               var to:Number = _loc1_ == this.hbxSel ? 1 : 0;
               if(fade.to != to)
               {
                  fade.to = to;
                  TweenMax.killTweensOf(fade);
                  TweenMax.to(fade,0.3,{
                     "t":to,
                     "onUpdate":this.hbxPaint,
                     "onUpdateParams":[_loc1_]
                  });
               }
               // new text takes the field's default colour, so repaint now as well
               this.hbxPaint(_loc1_);
            }
            _loc1_++;
         }
         var _loc11_:int = (_loc6_ + 7) / 8;
         if(_loc11_ < 1)
         {
            _loc11_ = 1;
         }
         this.hbxPageLbl.text = "PAGE " + (this.hbxPage + 1) + " / " + _loc11_ + "   " + _loc6_ + " MAPS";
      }
      
      // a card part way between its plain look (t = 0) and its selected look (t = 1)
      public function hbxPaint(param1:int) : void
      {
         var _loc2_:Sprite = this.hbxCards[param1];
         var _loc3_:Number = this.hbxFades[param1].t;
         this.hbxSelBg[param1].alpha = _loc3_;
         _loc2_.getChildAt(1).textColor = this.hbxMix(16777215,24462,_loc3_);
         _loc2_.getChildAt(2).textColor = this.hbxMix(11056320,9868950,_loc3_);
         _loc2_.getChildAt(3).textColor = 4172277;
      }

      public function hbxMix(param1:int, param2:int, param3:Number) : int
      {
         var _loc4_:int = (param1 >> 16 & 255) + ((param2 >> 16 & 255) - (param1 >> 16 & 255)) * param3;
         var _loc5_:int = (param1 >> 8 & 255) + ((param2 >> 8 & 255) - (param1 >> 8 & 255)) * param3;
         var _loc6_:int = (param1 & 255) + ((param2 & 255) - (param1 & 255)) * param3;
         return _loc4_ << 16 | _loc5_ << 8 | _loc6_;
      }

      public function hbxGridRows() : void
      {
         this.hbxRows = this.hbxGridMatch();
         this.hbxGridSet(0,0);
         // the list holds only the maps Hebnix has seen: ask it to search Steam,
         // then reload the list for a while as the results land
         var _loc1_:String = this.hbxSearch ? String(this.hbxSearch.text) : "";
         if(_loc1_ != "SEARCH" && _loc1_.length > 1 && _loc1_ != this.hbxQuery)
         {
            this.hbxQuery = _loc1_;
            DevUtil.Log("HBXSEARCH",_loc1_);
            this.hbxReloadAt = getTimer() + 1000;
            this.hbxReloadUntil = getTimer() + 20000;
         }
      }

      public function hbxGridMatch() : Array
      {
         var _loc1_:Array = WorkshopItems.getAllRows();
         var _loc2_:String = "";
         if(this.hbxSearch)
         {
            _loc2_ = String(this.hbxSearch.text).toLowerCase();
         }
         var _loc3_:Array = [];
         var _loc4_:int = 0;
         for(; _loc4_ < _loc1_.length; _loc4_++)
         {
            var _loc5_:* = _loc1_[_loc4_];
            if(String(_loc5_.Filename).indexOf("D") >= 0)
            {
               if(_loc2_.length != 0)
               {
                  if(String(_loc5_.Title).toLowerCase().indexOf(_loc2_) < 0)
                  {
                     continue;
                  }
               }
               _loc3_.push(_loc5_);
            }
         }
         return _loc3_;
      }
      
      public function hbxGridSet(param1:*, param2:*) : void
      {
         var _loc3_:int = int(this.hbxRows.length);
         var _loc4_:int = (_loc3_ + 7) / 8;
         if(_loc4_ < 1)
         {
            _loc4_ = 1;
         }
         if(param1 < 0)
         {
            param1 = 0;
         }
         if(param1 > _loc4_ - 1)
         {
            param1 = _loc4_ - 1;
         }
         var _loc5_:* = _loc3_ - 1 - param1 * 8;
         if(_loc5_ > 7)
         {
            _loc5_ = 7;
         }
         if(_loc5_ < 0)
         {
            _loc5_ = 0;
         }
         if(param2 > _loc5_)
         {
            param2 = _loc5_;
         }
         if(param2 < 0)
         {
            param2 = 0;
         }
         this.hbxPage = param1;
         this.hbxSel = param2;
         this.hbxGridDraw();
      }
      
      public function hbxGridGo() : void
      {
         var _loc1_:int = this.hbxPage * 8 + this.hbxSel;
         if(_loc1_ < this.hbxRows.length)
         {
            var _loc2_:* = this.hbxRows[_loc1_];
            if(!this.hbxAsked[_loc2_.FullPath])
            {
               this.hbxDownload(_loc2_);
            }
         }
      }
      
      public function hbxCardClick(param1:*) : void
      {
         var _loc2_:int = this.hbxCards.indexOf(param1.currentTarget);
         if(_loc2_ >= 0)
         {
            this.hbxGridSet(this.hbxPage,_loc2_);
            this.hbxGridGo();
         }
      }
      
      public function hbxCardOver(param1:*) : void
      {
         var _loc2_:int = this.hbxCards.indexOf(param1.currentTarget);
         if(_loc2_ >= 0)
         {
            if(_loc2_ != this.hbxSel)
            {
               this.hbxGridSet(this.hbxPage,_loc2_);
            }
         }
      }
      
      public function hbxGridKey(param1:*, param2:*, param3:*) : void
      {
         var _loc4_:Boolean = param2 == InputValue.KEY_UP;
         var _loc5_:* = this.hbxTyping();
         if(_loc5_)
         {
            if(param2 == InputValue.KEY_DOWN)
            {
               while(true)
               {
                  if(param1 != NavigationCode.ESCAPE)
                  {
                     if(param1 != NavigationCode.DOWN)
                     {
                        if(param1 != NavigationCode.ENTER)
                        {
                           break;
                        }
                        if(param3 == 32)
                        {
                           break;
                        }
                     }
                  }
                  this.stage.focus = null;
                  break;
               }
            }
         }
         else if(param1 == NavigationCode.ESCAPE)
         {
            if(_loc4_)
            {
               this.hbxToggleDl();
            }
         }
         else if(param1 == NavigationCode.ENTER)
         {
            if(_loc4_)
            {
               this.hbxGridGo();
            }
         }
         else if(param1 == NavigationCode.GAMEPAD_Y)
         {
            if(_loc4_)
            {
               this.hbxKeyboard();
            }
         }
         else if(!_loc4_)
         {
            while(true)
            {
               if(param1 != NavigationCode.GAMEPAD_L1)
               {
                  if(param1 != NavigationCode.PAGE_UP)
                  {
                     if(param1 != NavigationCode.GAMEPAD_R1)
                     {
                        if(param1 != NavigationCode.PAGE_DOWN)
                        {
                           if(param1 == NavigationCode.LEFT)
                           {
                              this.hbxGridSet(this.hbxPage,this.hbxSel - 1);
                              break;
                           }
                           if(param1 == NavigationCode.RIGHT)
                           {
                              this.hbxGridSet(this.hbxPage,this.hbxSel + 1);
                              break;
                           }
                           if(param1 == NavigationCode.UP)
                           {
                              if(this.hbxSel >= 4)
                              {
                                 this.hbxGridSet(this.hbxPage,this.hbxSel - 4);
                              }
                              break;
                           }
                           if(param1 == NavigationCode.DOWN)
                           {
                              if(this.hbxSel <= 3)
                              {
                                 this.hbxGridSet(this.hbxPage,this.hbxSel + 4);
                              }
                           }
                           break;
                        }
                     }
                     this.hbxGridSet(this.hbxPage + 1,this.hbxSel);
                     break;
                  }
               }
               this.hbxGridSet(this.hbxPage - 1,this.hbxSel);
               break;
            }
         }
      }
      
      public function hbxTyping() : *
      {
         var _loc1_:InteractiveObject = this.stage.focus;
         return Boolean(_loc1_) && Boolean(this.hbxSearch) && (_loc1_ == this.hbxSearch || _loc1_.parent == this.hbxSearch);
      }
      
      public function hbxGridOpen() : void
      {
         if(this.hbxCountDl() > 0)
         {
            this.hbxGridMake();
            this.hbxDl = true;
            this.workshopItemsList.visible = false;
            this.scrollBar.visible = false;
            this.closeButton.visible = false;
            this.titleLabel.visible = false;
            this.loadingLabel.visible = false;
            if(this.hbxLabel)
            {
               this.hbxLabel.visible = false;
            }
            var _loc1_:Number = Math.min(1,Math.min((UIScreen.ContentStageWidth - 60) / 1100,(UIScreen.ContentStageHeight - 60) / 650));
            var _loc2_:Sprite = this.hbxGrid;
            _loc2_.scaleX = _loc1_;
            _loc2_.scaleY = _loc1_;
            _loc2_.x = -550 * _loc1_;
            _loc2_.y = UIScreen.ContentStageHeight * 0.5 - this.y - 325 * _loc1_;
            if(!this.hbxBgSave)
            {
               this.hbxBgSave = [this.background.x,this.background.y,this.background.width,this.background.height];
            }
            this.background.width = 1100 * _loc1_;
            this.background.height = 650 * _loc1_;
            this.background.x = -550 * _loc1_;
            this.background.y = _loc2_.y;
            this.addChild(_loc2_);
            _loc2_.visible = true;
            this.hbxLegendOff();
            this.hbxLegendOn();
            // the legend's BACK leaves the downloader instead of the menu
            if(this._buttonLegend)
            {
               this._buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,close);
               this._buttonLegend.addEventListener(ButtonLegendEvent.GO_BACK,this.hbxDlKey);
            }
            if(this.hbxSearch)
            {
               this.hbxSearch.x = _loc2_.x + 880 * _loc1_;
               this.hbxSearch.y = _loc2_.y + 30 * _loc1_;
               this.addChild(this.hbxSearch);
            }
            this.hbxGridRows();
         }
      }
      
      public function hbxGridClose() : void
      {
         this.hbxLegendOff();
         this.hbxDl = false;
         this.hbxLegendOn();
         if(this._buttonLegend)
         {
            this._buttonLegend.removeEventListener(ButtonLegendEvent.GO_BACK,this.hbxDlKey);
            this._buttonLegend.addEventListener(ButtonLegendEvent.GO_BACK,close);
         }
         if(this.hbxBgSave)
         {
            this.background.x = this.hbxBgSave[0];
            this.background.y = this.hbxBgSave[1];
            this.background.width = this.hbxBgSave[2];
            this.background.height = this.hbxBgSave[3];
         }
         this.hbxGrid.visible = false;
         this.workshopItemsList.visible = true;
         this.scrollBar.visible = true;
         this.closeButton.visible = true;
         this.titleLabel.visible = true;
         this.loadingLabel.visible = true;
         if(this.hbxLabel)
         {
            this.hbxLabel.visible = true;
         }
         this.hbxSearch.text = "";
         this.hbxQuery = "";
         this.hbxReloadUntil = 0;
         this.handleWorkshopItemsChanged();
         this.hbxMake();
      }
      
      public function hbxKeyboard() : void
      {
         Shell.OnShowKeyboardComplete = this.hbxKbDone;
         Shell.ShowKeyboard("SEARCH","",false,String(this.hbxSearch.text),40);
      }
      
      public function hbxKbDone(param1:*) : void
      {
         if(this.hbxDl)
         {
            this.hbxSearch.text = param1;
            this.hbxGridRows();
         }
      }
   }
}

